//! Compile the existing image-processing DAG into a backend-aware GPU execution plan.
//!
//! This is a planning layer only: it identifies CPU/GPU passes, explicit transfer
//! boundaries, per-node ROIs and resource lifetimes. It does not submit GPU work.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::gpu::{GpuError, GpuGraphOperation, GpuKernelParameters};
use crate::graph::{GraphError, Node, NodeId, ProcessingGraph, Roi};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeExecution {
    Cpu,
    Gpu,
    /// Disabled single-input nodes forward their input without creating a resource.
    Passthrough,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TransferKind {
    Upload,
    Readback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct GpuTransfer {
    pub resource: NodeId,
    pub at_node: NodeId,
    pub kind: TransferKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuGraphPass {
    pub node: NodeId,
    pub execution: NodeExecution,
    pub inputs: Vec<NodeId>,
    pub output: NodeId,
    pub roi: Roi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuResourceLifetime {
    pub resource: NodeId,
    pub first_use: usize,
    pub last_use: usize,
    pub gpu_resident: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuGraphPlan {
    pub output: NodeId,
    pub passes: Vec<GpuGraphPass>,
    pub transfers: Vec<GpuTransfer>,
    /// Logical disabled-node IDs mapped to the physical resource they forward.
    pub aliases: BTreeMap<NodeId, NodeId>,
    pub resources: Vec<GpuResourceLifetime>,
}

/// Validated registry mapping graph operation IDs to concrete GPU implementations.
///
/// The CPU operation registry and parameter serialization remain independent.
#[derive(Default)]
pub struct GpuOperationRegistry {
    operations: BTreeMap<String, Arc<dyn GpuGraphOperation>>,
}

impl GpuOperationRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(
        &mut self,
        operation: Arc<dyn GpuGraphOperation>,
    ) -> Result<(), GpuRegistryError> {
        let id = operation.operation_id();
        if id.trim().is_empty() {
            return Err(GpuRegistryError::EmptyOperationId);
        }
        if self.operations.contains_key(id) {
            return Err(GpuRegistryError::DuplicateOperation(id.to_owned()));
        }
        self.operations.insert(id.to_owned(), operation);
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&Arc<dyn GpuGraphOperation>> {
        self.operations.get(id)
    }

    pub fn supported_operation_ids(&self) -> BTreeSet<String> {
        self.operations.keys().cloned().collect()
    }

    pub fn parameters_for(&self, node: &Node) -> Result<GpuKernelParameters, GpuRegistryError> {
        let implementation = self
            .get(&node.operation)
            .ok_or_else(|| GpuRegistryError::UnsupportedOperation(node.operation.clone()))?;
        let parameters = implementation
            .parameters_for(node)
            .map_err(GpuRegistryError::InvalidParameters)?;
        parameters
            .validate()
            .map_err(GpuRegistryError::InvalidParameters)?;
        Ok(parameters)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuRegistryError {
    EmptyOperationId,
    DuplicateOperation(String),
    UnsupportedOperation(String),
    InvalidParameters(GpuError),
}

impl std::fmt::Display for GpuRegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for GpuRegistryError {}

impl GpuGraphPlan {
    /// Compile only nodes required to produce the requested output at the ROI.
    ///
    /// gpu_operations contains stable operation IDs with validated GPU
    /// implementations. Sources and unsupported operations stay on CPU.
    /// Disabled single-input nodes are aliases and do not create resources.
    /// Transfers are emitted only where physical resource and consumer backends differ.
    pub fn compile(
        graph: &ProcessingGraph,
        output: NodeId,
        requested_roi: Roi,
        gpu_operations: &BTreeSet<String>,
    ) -> Result<Self, GraphError> {
        let required_rois = graph.required_rois(output, requested_roi)?;
        let order = graph.topological_order()?;
        let required_order: Vec<NodeId> = order
            .into_iter()
            .filter(|id| required_rois.contains_key(id))
            .collect();

        let positions: BTreeMap<NodeId, usize> = required_order
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, index))
            .collect();

        let mut execution_by_node = BTreeMap::new();
        let mut physical_resource_by_node = BTreeMap::new();
        let mut aliases = BTreeMap::new();

        for id in &required_order {
            let node = graph.node(*id).ok_or(GraphError::UnknownNode(*id))?;
            if !node.enabled && node.inputs.len() == 1 {
                let input = node.inputs[0];
                let physical = physical_resource_by_node
                    .get(&input)
                    .copied()
                    .ok_or(GraphError::MissingInput { node: *id, input })?;
                physical_resource_by_node.insert(*id, physical);
                aliases.insert(*id, physical);
                execution_by_node.insert(*id, NodeExecution::Passthrough);
            } else {
                let execution = if node.enabled
                    && !node.inputs.is_empty()
                    && gpu_operations.contains(&node.operation)
                {
                    NodeExecution::Gpu
                } else {
                    NodeExecution::Cpu
                };
                execution_by_node.insert(*id, execution);
                physical_resource_by_node.insert(*id, *id);
            }
        }

        let mut passes = Vec::with_capacity(required_order.len());
        let mut transfers = BTreeSet::new();
        for id in &required_order {
            let node = graph.node(*id).ok_or(GraphError::UnknownNode(*id))?;
            let execution = execution_by_node[id];
            if execution != NodeExecution::Passthrough {
                for input in &node.inputs {
                    let resource = physical_resource_by_node.get(input).copied().ok_or(
                        GraphError::MissingInput {
                            node: *id,
                            input: *input,
                        },
                    )?;
                    let input_execution = execution_by_node[&resource];
                    if input_execution != execution {
                        transfers.insert(GpuTransfer {
                            resource,
                            at_node: *id,
                            kind: match execution {
                                NodeExecution::Gpu => TransferKind::Upload,
                                NodeExecution::Cpu => TransferKind::Readback,
                                NodeExecution::Passthrough => unreachable!(),
                            },
                        });
                    }
                }
            }
            passes.push(GpuGraphPass {
                node: *id,
                execution,
                inputs: node.inputs.clone(),
                output: *id,
                roi: required_rois[id],
            });
        }

        let mut last_use: BTreeMap<NodeId, usize> = required_order
            .iter()
            .filter(|id| physical_resource_by_node[id] == **id)
            .map(|id| (*id, positions[id]))
            .collect();
        for consumer in &required_order {
            let consumer_index = positions[consumer];
            let node = graph
                .node(*consumer)
                .ok_or(GraphError::UnknownNode(*consumer))?;
            for input in &node.inputs {
                let resource = physical_resource_by_node.get(input).copied().ok_or(
                    GraphError::MissingInput {
                        node: *consumer,
                        input: *input,
                    },
                )?;
                if let Some(last) = last_use.get_mut(&resource) {
                    *last = (*last).max(consumer_index);
                }
            }
        }

        // The requested output remains live until the host consumes the final
        // result, even when it has no downstream graph consumer.
        let output_resource = physical_resource_by_node[&output];
        let resources = required_order
            .iter()
            .filter(|id| physical_resource_by_node[id] == **id)
            .map(|id| GpuResourceLifetime {
                resource: *id,
                first_use: positions[id],
                last_use: if *id == output_resource {
                    required_order.len()
                } else {
                    last_use[id]
                },
                gpu_resident: execution_by_node[id] == NodeExecution::Gpu,
            })
            .collect();

        Ok(Self {
            output,
            passes,
            transfers: transfers.into_iter().collect(),
            aliases,
            resources,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{Node, RoiHalo};

    fn roi() -> Roi {
        Roi {
            x: 4,
            y: 6,
            width: 32,
            height: 24,
            scale_milli: 1000,
        }
    }

    fn insert(
        graph: &mut ProcessingGraph,
        id: u64,
        inputs: &[u64],
        operation: &str,
        enabled: bool,
        halo: RoiHalo,
    ) {
        graph
            .insert(Node {
                id: NodeId(id),
                inputs: inputs.iter().copied().map(NodeId).collect(),
                operation: operation.into(),
                parameter_fingerprint: [id as u8; 32],
                algorithm_version: 1,
                enabled,
                input_halo: halo,
            })
            .unwrap();
    }

    #[test]
    fn gpu_chain_has_one_upload_and_no_intermediate_readback() {
        let mut graph = ProcessingGraph::default();
        insert(&mut graph, 1, &[], "source", true, RoiHalo::default());
        insert(&mut graph, 2, &[1], "exposure", true, RoiHalo::default());
        insert(&mut graph, 3, &[2], "exposure", true, RoiHalo::default());
        let supported = BTreeSet::from(["exposure".to_string()]);
        let plan = GpuGraphPlan::compile(&graph, NodeId(3), roi(), &supported).unwrap();

        assert_eq!(plan.passes.len(), 3);
        assert_eq!(plan.passes[0].execution, NodeExecution::Cpu);
        assert_eq!(plan.passes[1].execution, NodeExecution::Gpu);
        assert_eq!(plan.passes[2].execution, NodeExecution::Gpu);
        assert_eq!(
            plan.transfers,
            vec![GpuTransfer {
                resource: NodeId(1),
                at_node: NodeId(2),
                kind: TransferKind::Upload,
            }]
        );
        assert_eq!(plan.resources[1].last_use, 2);
        assert!(plan.resources[1].gpu_resident);
    }

    #[test]
    fn fan_out_reads_back_only_for_the_cpu_consumer() {
        let mut graph = ProcessingGraph::default();
        insert(&mut graph, 1, &[], "source", true, RoiHalo::default());
        insert(&mut graph, 2, &[1], "exposure", true, RoiHalo::default());
        insert(&mut graph, 3, &[2], "exposure", true, RoiHalo::default());
        insert(&mut graph, 4, &[2], "cpu-only", true, RoiHalo::default());
        insert(&mut graph, 5, &[3, 4], "combine", true, RoiHalo::default());
        let supported = BTreeSet::from(["exposure".to_string()]);
        let plan = GpuGraphPlan::compile(&graph, NodeId(5), roi(), &supported).unwrap();

        assert!(plan.transfers.contains(&GpuTransfer {
            resource: NodeId(1),
            at_node: NodeId(2),
            kind: TransferKind::Upload,
        }));
        assert!(plan.transfers.contains(&GpuTransfer {
            resource: NodeId(2),
            at_node: NodeId(4),
            kind: TransferKind::Readback,
        }));
        assert!(!plan.transfers.iter().any(|transfer| {
            transfer.resource == NodeId(2)
                && transfer.at_node == NodeId(3)
                && transfer.kind == TransferKind::Readback
        }));
        assert_eq!(plan.resources[1].last_use, 3);
    }

    #[test]
    fn disabled_nodes_are_aliases_and_do_not_create_cpu_gpu_boundaries() {
        let mut graph = ProcessingGraph::default();
        insert(&mut graph, 1, &[], "source", true, RoiHalo::default());
        insert(&mut graph, 2, &[1], "exposure", false, RoiHalo::default());
        insert(&mut graph, 3, &[2], "exposure", true, RoiHalo::default());
        insert(&mut graph, 4, &[3], "exposure", true, RoiHalo::default());
        let supported = BTreeSet::from(["exposure".to_string()]);
        let plan = GpuGraphPlan::compile(&graph, NodeId(4), roi(), &supported).unwrap();

        assert_eq!(plan.passes[1].execution, NodeExecution::Passthrough);
        assert_eq!(plan.aliases.get(&NodeId(2)), Some(&NodeId(1)));
        assert_eq!(plan.passes[2].execution, NodeExecution::Gpu);
        assert_eq!(
            plan.transfers,
            vec![GpuTransfer {
                resource: NodeId(1),
                at_node: NodeId(3),
                kind: TransferKind::Upload,
            }]
        );
        let source = plan
            .resources
            .iter()
            .find(|r| r.resource == NodeId(1))
            .unwrap();
        assert_eq!(source.last_use, 2);
        assert!(!plan.resources.iter().any(|r| r.resource == NodeId(2)));
    }

    #[test]
    fn passthrough_after_gpu_keeps_the_same_resident_resource() {
        let mut graph = ProcessingGraph::default();
        insert(&mut graph, 1, &[], "source", true, RoiHalo::default());
        insert(&mut graph, 2, &[1], "exposure", true, RoiHalo::default());
        insert(&mut graph, 3, &[2], "exposure", false, RoiHalo::default());
        insert(&mut graph, 4, &[3], "exposure", true, RoiHalo::default());
        let supported = BTreeSet::from(["exposure".to_string()]);
        let plan = GpuGraphPlan::compile(&graph, NodeId(4), roi(), &supported).unwrap();

        assert_eq!(plan.aliases.get(&NodeId(3)), Some(&NodeId(2)));
        assert_eq!(plan.passes[3].execution, NodeExecution::Gpu);
        assert_eq!(plan.transfers.len(), 1);
        assert_eq!(plan.transfers[0].kind, TransferKind::Upload);
        assert_eq!(plan.transfers[0].resource, NodeId(1));
        assert_eq!(plan.transfers[0].at_node, NodeId(2));
        let resident = plan
            .resources
            .iter()
            .find(|r| r.resource == NodeId(2))
            .unwrap();
        assert_eq!(resident.last_use, 3);
        assert!(resident.gpu_resident);
    }

    #[test]
    fn requested_gpu_output_lives_until_terminal_readback() {
        let mut graph = ProcessingGraph::default();
        insert(&mut graph, 1, &[], "source", true, RoiHalo::default());
        insert(&mut graph, 2, &[1], "exposure", true, RoiHalo::default());
        let supported = BTreeSet::from(["exposure".to_string()]);
        let plan = GpuGraphPlan::compile(&graph, NodeId(2), roi(), &supported).unwrap();

        let output = plan
            .resources
            .iter()
            .find(|resource| resource.resource == NodeId(2))
            .unwrap();
        assert_eq!(output.last_use, plan.passes.len());
        assert!(output.gpu_resident);
    }

    #[test]
    fn roi_halos_are_preserved_in_compiled_passes() {
        let mut graph = ProcessingGraph::default();
        insert(&mut graph, 1, &[], "source", true, RoiHalo::default());
        insert(
            &mut graph,
            2,
            &[1],
            "exposure",
            true,
            RoiHalo {
                left: 2,
                top: 1,
                right: 3,
                bottom: 4,
            },
        );
        let supported = BTreeSet::from(["exposure".to_string()]);
        let plan = GpuGraphPlan::compile(&graph, NodeId(2), roi(), &supported).unwrap();
        assert_eq!(plan.passes[1].roi, roi());
        assert_eq!(plan.passes[0].roi.x, roi().x - 2);
        assert_eq!(plan.passes[0].roi.y, roi().y - 1);
        assert_eq!(plan.passes[0].roi.width, roi().width + 5);
        assert_eq!(plan.passes[0].roi.height, roi().height + 5);
    }
}

#[cfg(test)]
mod registry_tests {
    use super::*;
    use crate::graph::RoiHalo;

    struct ExposureGpu {
        stops: f32,
    }

    impl GpuGraphOperation for ExposureGpu {
        fn operation_id(&self) -> &'static str {
            "exposure"
        }

        fn parameters_for(&self, _: &Node) -> Result<GpuKernelParameters, GpuError> {
            Ok(GpuKernelParameters::Exposure { stops: self.stops })
        }
    }

    fn test_node(id: &str) -> Node {
        Node {
            id: NodeId(2),
            inputs: vec![NodeId(1)],
            operation: id.into(),
            parameter_fingerprint: [0xAA; 32],
            algorithm_version: 1,
            enabled: true,
            input_halo: RoiHalo::default(),
        }
    }

    #[test]
    fn registry_resolves_typed_parameters_by_stable_operation_id() {
        let mut registry = GpuOperationRegistry::new();
        registry
            .register(Arc::new(ExposureGpu { stops: 1.25 }))
            .unwrap();

        assert_eq!(
            registry.supported_operation_ids(),
            BTreeSet::from(["exposure".into()])
        );
        assert_eq!(
            registry.parameters_for(&test_node("exposure")).unwrap(),
            GpuKernelParameters::Exposure { stops: 1.25 }
        );
    }

    #[test]
    fn registry_rejects_duplicate_and_unknown_ids() {
        let mut registry = GpuOperationRegistry::new();
        registry
            .register(Arc::new(ExposureGpu { stops: 1.0 }))
            .unwrap();

        assert_eq!(
            registry
                .register(Arc::new(ExposureGpu { stops: 2.0 }))
                .unwrap_err(),
            GpuRegistryError::DuplicateOperation("exposure".into())
        );
        assert_eq!(
            registry.parameters_for(&test_node("other")).unwrap_err(),
            GpuRegistryError::UnsupportedOperation("other".into())
        );
    }

    #[test]
    fn registry_validates_parameters_before_dispatch() {
        let mut registry = GpuOperationRegistry::new();
        registry
            .register(Arc::new(ExposureGpu { stops: f32::NAN }))
            .unwrap();

        assert!(matches!(
            registry.parameters_for(&test_node("exposure")),
            Err(GpuRegistryError::InvalidParameters(_))
        ));
    }
}
