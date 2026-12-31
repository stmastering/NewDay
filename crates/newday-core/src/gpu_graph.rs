//! Compile the existing image-processing DAG into a backend-aware GPU execution plan.
//!
//! This is a planning layer only: it identifies CPU/GPU passes, explicit transfer
//! boundaries, per-node ROIs and resource lifetimes. It does not submit GPU work.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::gpu::{GpuError, GpuGraphOperation, GpuKernel, GpuKernelParameters};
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
#[derive(Default)]
pub struct GpuOperationRegistry {
    operations: BTreeMap<String, Arc<dyn GpuGraphOperation>>,
}

impl GpuOperationRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Check the complete requested execution path before creating GPU resources.
    ///
    /// The initial runner deliberately accepts only a single-source unary chain with
    /// matching zero-halo ROIs. Unsupported nodes, missing parameters and stale
    /// fingerprints are returned to the caller as preflight errors so it can select
    /// the existing CPU executor without partially submitting GPU work.
    pub fn validate_linear_chain(
        &self,
        graph: &ProcessingGraph,
        output: NodeId,
        requested_roi: Roi,
        graph_parameters: &GpuGraphParameters,
    ) -> Result<Vec<NodeId>, GpuPreflightError> {
        let required = graph
            .required_rois(output, requested_roi)
            .map_err(GpuPreflightError::Graph)?;
        let order = graph
            .topological_order()
            .map_err(GpuPreflightError::Graph)?;
        let ordered: Vec<NodeId> = order
            .into_iter()
            .filter(|id| required.contains_key(id))
            .collect();
        if ordered.is_empty() {
            return Err(GpuPreflightError::Graph(GraphError::UnknownNode(output)));
        }

        let mut physical_by_node = BTreeMap::new();
        let mut source = None;
        for id in &ordered {
            let node = graph
                .node(*id)
                .ok_or(GpuPreflightError::Graph(GraphError::UnknownNode(*id)))?;
            let roi = required[id];

            if node.input_halo != Default::default() {
                return Err(GpuPreflightError::UnsupportedHalo(*id));
            }

            match node.inputs.as_slice() {
                [] => {
                    if source.replace(*id).is_some() {
                        return Err(GpuPreflightError::NotLinearChain(*id));
                    }
                    physical_by_node.insert(*id, *id);
                }
                [input] => {
                    let physical_input = *physical_by_node
                        .get(input)
                        .ok_or(GpuPreflightError::NotLinearChain(*id))?;
                    let input_roi = required.get(input).ok_or(GpuPreflightError::Graph(
                        GraphError::MissingInput {
                            node: *id,
                            input: *input,
                        },
                    ))?;
                    if *input_roi != roi {
                        return Err(GpuPreflightError::RoiMismatch(*id));
                    }

                    if !node.enabled {
                        physical_by_node.insert(*id, physical_input);
                        continue;
                    }

                    self.parameters_for(node, graph_parameters)
                        .map_err(|error| GpuPreflightError::Registry { node: *id, error })?;
                    physical_by_node.insert(*id, *id);
                }
                _ => return Err(GpuPreflightError::NotLinearChain(*id)),
            }
        }

        if source.is_none() || !physical_by_node.contains_key(&output) {
            return Err(GpuPreflightError::NotLinearChain(output));
        }

        // Enforce a single consumer for each live physical resource.
        let mut consumer_counts = BTreeMap::<NodeId, usize>::new();
        for consumer_id in &ordered {
            let consumer = graph.node(*consumer_id).ok_or(GpuPreflightError::Graph(
                GraphError::UnknownNode(*consumer_id),
            ))?;
            if !consumer.enabled {
                continue;
            }
            for input in &consumer.inputs {
                let resource = *physical_by_node
                    .get(input)
                    .ok_or(GpuPreflightError::NotLinearChain(*consumer_id))?;
                *consumer_counts.entry(resource).or_default() += 1;
            }
        }
        let output_resource = physical_by_node[&output];
        if consumer_counts
            .iter()
            .any(|(resource, count)| *resource != output_resource && *count > 1)
        {
            return Err(GpuPreflightError::NotLinearChain(output));
        }

        Ok(ordered)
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

    pub fn parameters_for(
        &self,
        node: &Node,
        graph_parameters: &GpuGraphParameters,
    ) -> Result<GpuKernelParameters, GpuRegistryError> {
        let operation = self
            .get(&node.operation)
            .ok_or_else(|| GpuRegistryError::UnsupportedOperation(node.operation.clone()))?;
        let parameters = graph_parameters.parameters_for(node)?;
        if parameters.kernel() != operation.kernel() {
            return Err(GpuRegistryError::KernelMismatch {
                operation: node.operation.clone(),
                expected: operation.kernel(),
                actual: parameters.kernel(),
            });
        }
        Ok(parameters)
    }
}

/// A typed GPU parameter snapshot tied to the exact cache fingerprint of a node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuNodeParameters {
    pub parameter_fingerprint: [u8; 32],
    pub parameters: GpuKernelParameters,
}

impl GpuNodeParameters {
    pub fn new(
        parameter_fingerprint: [u8; 32],
        parameters: GpuKernelParameters,
    ) -> Result<Self, GpuRegistryError> {
        parameters
            .validate()
            .map_err(GpuRegistryError::InvalidParameters)?;
        Ok(Self {
            parameter_fingerprint,
            parameters,
        })
    }

    pub fn validate_for(&self, node: &Node) -> Result<(), GpuRegistryError> {
        if self.parameter_fingerprint != node.parameter_fingerprint {
            return Err(GpuRegistryError::ParameterFingerprintMismatch { node: node.id });
        }
        self.parameters
            .validate()
            .map_err(GpuRegistryError::InvalidParameters)
    }
}

/// Immutable-at-use per-node GPU parameter map supplied by the graph/document layer.
/// It deliberately does not alter the existing CPU graph request or operation APIs.
#[derive(Debug, Default, Clone)]
pub struct GpuGraphParameters {
    nodes: BTreeMap<NodeId, GpuNodeParameters>,
}

impl GpuGraphParameters {
    pub fn insert(
        &mut self,
        node: NodeId,
        parameters: GpuNodeParameters,
    ) -> Result<(), GpuRegistryError> {
        if self.nodes.contains_key(&node) {
            return Err(GpuRegistryError::DuplicateNodeParameters(node));
        }
        self.nodes.insert(node, parameters);
        Ok(())
    }

    pub fn get(&self, node: NodeId) -> Option<&GpuNodeParameters> {
        self.nodes.get(&node)
    }

    pub fn parameters_for(&self, node: &Node) -> Result<GpuKernelParameters, GpuRegistryError> {
        let snapshot = self
            .get(node.id)
            .ok_or(GpuRegistryError::MissingNodeParameters(node.id))?;
        snapshot.validate_for(node)?;
        Ok(snapshot.parameters)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuPreflightError {
    Graph(GraphError),
    Registry {
        node: NodeId,
        error: GpuRegistryError,
    },
    UnsupportedHalo(NodeId),
    NotLinearChain(NodeId),
    RoiMismatch(NodeId),
}

impl std::fmt::Display for GpuPreflightError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for GpuPreflightError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuRegistryError {
    EmptyOperationId,
    DuplicateOperation(String),
    UnsupportedOperation(String),
    InvalidParameters(GpuError),
    MissingNodeParameters(NodeId),
    DuplicateNodeParameters(NodeId),
    ParameterFingerprintMismatch {
        node: NodeId,
    },
    KernelMismatch {
        operation: String,
        expected: GpuKernel,
        actual: GpuKernel,
    },
}

impl std::fmt::Display for GpuRegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for GpuRegistryError {}

impl GpuGraphPlan {
    /// Compile using the validated GPU operation registry as the capability source.
    /// GPU nodes whose parameters are unavailable or stale are not selected here;
    /// parameter validation is performed at dispatch before any resource is modified.
    pub fn compile_with_registry(
        graph: &ProcessingGraph,
        output: NodeId,
        requested_roi: Roi,
        registry: &GpuOperationRegistry,
    ) -> Result<Self, GraphError> {
        Self::compile(
            graph,
            output,
            requested_roi,
            &registry.supported_operation_ids(),
        )
    }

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
    fn registry_compiles_a_plan_with_its_registered_operation_ids() {
        struct Exposure;
        impl GpuGraphOperation for Exposure {
            fn operation_id(&self) -> &'static str {
                "exposure"
            }

            fn kernel(&self) -> GpuKernel {
                GpuKernel::ExposureRgba32Float
            }
        }

        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();

        let mut graph = ProcessingGraph::default();
        insert(&mut graph, 1, &[], "source", true, RoiHalo::default());
        insert(&mut graph, 2, &[1], "exposure", true, RoiHalo::default());
        insert(&mut graph, 3, &[2], "cpu-only", true, RoiHalo::default());

        let plan =
            GpuGraphPlan::compile_with_registry(&graph, NodeId(3), roi(), &registry).unwrap();

        assert_eq!(plan.passes[1].execution, NodeExecution::Gpu);
        assert_eq!(plan.passes[2].execution, NodeExecution::Cpu);
        assert!(plan.transfers.contains(&GpuTransfer {
            resource: NodeId(1),
            at_node: NodeId(2),
            kind: TransferKind::Upload,
        }));
        assert!(plan.transfers.contains(&GpuTransfer {
            resource: NodeId(2),
            at_node: NodeId(3),
            kind: TransferKind::Readback,
        }));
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
    fn aliased_fan_out_keeps_gpu_resource_until_last_physical_consumer() {
        let mut graph = ProcessingGraph::default();
        insert(&mut graph, 1, &[], "source", true, RoiHalo::default());
        insert(&mut graph, 2, &[1], "exposure", true, RoiHalo::default());
        // This disabled node aliases node 2 rather than allocating a new resource.
        insert(&mut graph, 3, &[2], "exposure", false, RoiHalo::default());
        insert(&mut graph, 4, &[2], "exposure", true, RoiHalo::default());
        // The terminal CPU node consumes both the alias and the GPU branch.
        insert(&mut graph, 5, &[3, 4], "combine", true, RoiHalo::default());

        let supported = BTreeSet::from(["exposure".to_string()]);
        let plan = GpuGraphPlan::compile(&graph, NodeId(5), roi(), &supported).unwrap();

        assert_eq!(plan.aliases.get(&NodeId(3)), Some(&NodeId(2)));
        let shared = plan
            .resources
            .iter()
            .find(|resource| resource.resource == NodeId(2))
            .unwrap();
        // Node 2 is physically consumed by node 4 and remains live through
        // node 5, which consumes the disabled alias (node 3).
        assert_eq!(shared.last_use, 4);
        assert!(shared.gpu_resident);
        assert!(plan.transfers.contains(&GpuTransfer {
            resource: NodeId(2),
            at_node: NodeId(5),
            kind: TransferKind::Readback,
        }));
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

    #[test]
    fn gpu_fan_out_plan_retains_shared_intermediate_through_both_gpu_consumers() {
        let mut graph = ProcessingGraph::default();
        insert(&mut graph, 1, &[], "source", true, RoiHalo::default());
        insert(&mut graph, 2, &[1], "exposure", true, RoiHalo::default());
        insert(&mut graph, 3, &[2], "exposure", true, RoiHalo::default());
        insert(&mut graph, 4, &[2], "exposure", true, RoiHalo::default());
        insert(&mut graph, 5, &[3, 4], "combine", true, RoiHalo::default());

        let supported = BTreeSet::from(["exposure".to_string()]);
        let plan = GpuGraphPlan::compile(&graph, NodeId(5), roi(), &supported).unwrap();

        assert_eq!(
            plan.passes
                .iter()
                .map(|pass| pass.execution)
                .collect::<Vec<_>>(),
            vec![
                NodeExecution::Cpu,
                NodeExecution::Gpu,
                NodeExecution::Gpu,
                NodeExecution::Gpu,
                NodeExecution::Cpu,
            ]
        );
        // The source is uploaded once; both branches consume the same resident
        // intermediate without an intervening host readback.
        assert_eq!(
            plan.transfers
                .iter()
                .filter(|transfer| transfer.resource == NodeId(1)
                    && transfer.kind == TransferKind::Upload)
                .count(),
            1
        );
        assert!(!plan.transfers.iter().any(|transfer| {
            transfer.resource == NodeId(2) && transfer.kind == TransferKind::Readback
        }));

        let shared = plan
            .resources
            .iter()
            .find(|resource| resource.resource == NodeId(2))
            .unwrap();
        assert_eq!(shared.last_use, 3);
        assert!(shared.gpu_resident);

        for branch in [NodeId(3), NodeId(4)] {
            assert!(plan.transfers.contains(&GpuTransfer {
                resource: branch,
                at_node: NodeId(5),
                kind: TransferKind::Readback,
            }));
            let resource = plan
                .resources
                .iter()
                .find(|resource| resource.resource == branch)
                .unwrap();
            assert_eq!(resource.last_use, 4);
            assert!(resource.gpu_resident);
        }
    }
}

#[cfg(test)]
mod preflight_tests {
    use super::*;
    use crate::graph::RoiHalo;

    struct Exposure;
    impl GpuGraphOperation for Exposure {
        fn operation_id(&self) -> &'static str {
            "exposure"
        }
        fn kernel(&self) -> GpuKernel {
            GpuKernel::ExposureRgba32Float
        }
    }

    fn roi() -> Roi {
        Roi {
            x: 0,
            y: 0,
            width: 8,
            height: 8,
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
        fingerprint: u8,
    ) {
        graph
            .insert(Node {
                id: NodeId(id),
                inputs: inputs.iter().copied().map(NodeId).collect(),
                operation: operation.into(),
                parameter_fingerprint: [fingerprint; 32],
                algorithm_version: 1,
                enabled,
                input_halo: halo,
            })
            .unwrap();
    }

    fn registry_and_parameters(nodes: &[Node]) -> (GpuOperationRegistry, GpuGraphParameters) {
        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(Exposure)).unwrap();
        let mut parameters = GpuGraphParameters::default();
        for node in nodes {
            parameters
                .insert(
                    node.id,
                    GpuNodeParameters::new(
                        node.parameter_fingerprint,
                        GpuKernelParameters::Exposure { stops: 0.5 },
                    )
                    .unwrap(),
                )
                .unwrap();
        }
        (registry, parameters)
    }

    #[test]
    fn preflight_accepts_single_source_unary_chain_and_disabled_aliases() {
        let mut graph = ProcessingGraph::default();
        insert(&mut graph, 1, &[], "source", true, RoiHalo::default(), 1);
        insert(&mut graph, 2, &[1], "exposure", true, RoiHalo::default(), 2);
        insert(
            &mut graph,
            3,
            &[2],
            "exposure",
            false,
            RoiHalo::default(),
            3,
        );
        insert(&mut graph, 4, &[3], "exposure", true, RoiHalo::default(), 4);
        let nodes = graph
            .topological_order()
            .unwrap()
            .iter()
            .filter_map(|id| graph.node(*id).cloned())
            .collect::<Vec<_>>();
        let (registry, parameters) = registry_and_parameters(&nodes);

        let chain = registry
            .validate_linear_chain(&graph, NodeId(4), roi(), &parameters)
            .unwrap();
        assert_eq!(chain, vec![NodeId(1), NodeId(2), NodeId(3), NodeId(4)]);
    }

    #[test]
    fn preflight_rejects_missing_stale_and_unsupported_operation_parameters() {
        let mut graph = ProcessingGraph::default();
        insert(&mut graph, 1, &[], "source", true, RoiHalo::default(), 1);
        insert(&mut graph, 2, &[1], "exposure", true, RoiHalo::default(), 2);
        let nodes = vec![graph.node(NodeId(2)).unwrap().clone()];
        let (registry, complete) = registry_and_parameters(&nodes);

        assert!(matches!(
            registry.validate_linear_chain(
                &graph,
                NodeId(2),
                roi(),
                &GpuGraphParameters::default()
            ),
            Err(GpuPreflightError::Registry {
                node: NodeId(2),
                error: GpuRegistryError::MissingNodeParameters(NodeId(2))
            })
        ));

        let mut stale = GpuGraphParameters::default();
        stale
            .insert(
                NodeId(2),
                GpuNodeParameters::new([99; 32], GpuKernelParameters::Exposure { stops: 0.5 })
                    .unwrap(),
            )
            .unwrap();
        assert!(matches!(
            registry.validate_linear_chain(&graph, NodeId(2), roi(), &stale),
            Err(GpuPreflightError::Registry {
                error: GpuRegistryError::ParameterFingerprintMismatch { node: NodeId(2) },
                ..
            })
        ));

        let mut unsupported = ProcessingGraph::default();
        insert(
            &mut unsupported,
            1,
            &[],
            "source",
            true,
            RoiHalo::default(),
            1,
        );
        insert(
            &mut unsupported,
            2,
            &[1],
            "other",
            true,
            RoiHalo::default(),
            2,
        );
        assert!(matches!(
            registry.validate_linear_chain(&unsupported, NodeId(2), roi(), &complete),
            Err(GpuPreflightError::Registry {
                error: GpuRegistryError::UnsupportedOperation(_),
                ..
            })
        ));
    }

    #[test]
    fn preflight_rejects_fan_out_multiple_sources_and_halo() {
        let mut graph = ProcessingGraph::default();
        insert(&mut graph, 1, &[], "source", true, RoiHalo::default(), 1);
        insert(&mut graph, 2, &[1], "exposure", true, RoiHalo::default(), 2);
        insert(&mut graph, 3, &[2], "exposure", true, RoiHalo::default(), 3);
        insert(&mut graph, 4, &[2], "exposure", true, RoiHalo::default(), 4);
        insert(
            &mut graph,
            5,
            &[3, 4],
            "combine",
            true,
            RoiHalo::default(),
            5,
        );
        let nodes = vec![
            graph.node(NodeId(2)).unwrap().clone(),
            graph.node(NodeId(3)).unwrap().clone(),
            graph.node(NodeId(4)).unwrap().clone(),
        ];
        let (registry, parameters) = registry_and_parameters(&nodes);
        assert!(matches!(
            registry.validate_linear_chain(&graph, NodeId(5), roi(), &parameters),
            Err(GpuPreflightError::NotLinearChain(_))
        ));

        let mut halo_graph = ProcessingGraph::default();
        insert(
            &mut halo_graph,
            10,
            &[],
            "source",
            true,
            RoiHalo::default(),
            10,
        );
        insert(
            &mut halo_graph,
            11,
            &[10],
            "exposure",
            true,
            RoiHalo {
                left: 1,
                top: 0,
                right: 0,
                bottom: 0,
            },
            11,
        );
        let halo_nodes = vec![halo_graph.node(NodeId(11)).unwrap().clone()];
        let (_, halo_parameters) = registry_and_parameters(&halo_nodes);
        assert!(matches!(
            registry.validate_linear_chain(&halo_graph, NodeId(11), roi(), &halo_parameters),
            Err(GpuPreflightError::UnsupportedHalo(NodeId(11)))
        ));
    }
}

#[cfg(test)]
mod registry_tests {
    use super::*;
    use crate::graph::RoiHalo;

    struct ExposureGpu;

    impl GpuGraphOperation for ExposureGpu {
        fn operation_id(&self) -> &'static str {
            "exposure"
        }

        fn kernel(&self) -> GpuKernel {
            GpuKernel::ExposureRgba32Float
        }
    }

    fn node(id: u64, fingerprint: [u8; 32]) -> Node {
        Node {
            id: NodeId(id),
            inputs: vec![NodeId(1)],
            operation: "exposure".into(),
            parameter_fingerprint: fingerprint,
            algorithm_version: 1,
            enabled: true,
            input_halo: RoiHalo::default(),
        }
    }

    fn parameter(node: &Node, stops: f32) -> GpuNodeParameters {
        GpuNodeParameters::new(
            node.parameter_fingerprint,
            GpuKernelParameters::Exposure { stops },
        )
        .unwrap()
    }

    #[test]
    fn resolves_independent_node_parameters() {
        let first = node(2, [2; 32]);
        let second = node(3, [3; 32]);
        let mut values = GpuGraphParameters::default();
        values.insert(first.id, parameter(&first, 0.5)).unwrap();
        values.insert(second.id, parameter(&second, 2.0)).unwrap();

        let mut registry = GpuOperationRegistry::new();
        registry.register(Arc::new(ExposureGpu)).unwrap();
        assert_eq!(
            registry.parameters_for(&first, &values).unwrap(),
            GpuKernelParameters::Exposure { stops: 0.5 }
        );
        assert_eq!(
            registry.parameters_for(&second, &values).unwrap(),
            GpuKernelParameters::Exposure { stops: 2.0 }
        );
    }

    #[test]
    fn rejects_missing_duplicate_stale_and_invalid_parameters() {
        let node = node(2, [2; 32]);
        let mut values = GpuGraphParameters::default();
        assert_eq!(
            values.parameters_for(&node),
            Err(GpuRegistryError::MissingNodeParameters(node.id))
        );
        let value = parameter(&node, 1.0);
        values.insert(node.id, value).unwrap();
        assert_eq!(
            values.insert(node.id, value),
            Err(GpuRegistryError::DuplicateNodeParameters(node.id))
        );
        let changed = Node {
            parameter_fingerprint: [9; 32],
            ..node.clone()
        };
        assert_eq!(
            values.parameters_for(&changed),
            Err(GpuRegistryError::ParameterFingerprintMismatch { node: node.id })
        );
        assert!(GpuNodeParameters::new(
            node.parameter_fingerprint,
            GpuKernelParameters::Exposure { stops: f32::NAN },
        )
        .is_err());
    }

    #[test]
    fn rejects_empty_duplicate_and_unknown_operation_ids() {
        struct EmptyOperation;
        impl GpuGraphOperation for EmptyOperation {
            fn operation_id(&self) -> &'static str {
                " "
            }

            fn kernel(&self) -> GpuKernel {
                GpuKernel::ExposureRgba32Float
            }
        }

        let mut registry = GpuOperationRegistry::new();
        assert_eq!(
            registry.register(Arc::new(EmptyOperation)).unwrap_err(),
            GpuRegistryError::EmptyOperationId
        );
        registry.register(Arc::new(ExposureGpu)).unwrap();
        assert_eq!(
            registry.register(Arc::new(ExposureGpu)).unwrap_err(),
            GpuRegistryError::DuplicateOperation("exposure".into())
        );
        let unknown = Node {
            operation: "other".into(),
            ..node(2, [2; 32])
        };
        assert_eq!(
            registry.parameters_for(&unknown, &GpuGraphParameters::default()),
            Err(GpuRegistryError::UnsupportedOperation("other".into()))
        );
    }
}
