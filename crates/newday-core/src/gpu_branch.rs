//! Runtime-side lifetime ledger for branch-aware GPU execution.
//!
//! The ledger is deliberately backend-neutral. It turns a compiled graph plan
//! into explicit per-resource consumer, cache-pin, submission and output holds.
//! A future branch executor must pair these holds with the corresponding
//! `GpuResidentReadLease`, `GpuResidentCachePin` and submission receipts;
//! this type alone does not dispatch GPU work or enable graph fan-out.

use std::collections::{BTreeMap, BTreeSet};

use crate::gpu_graph::GpuGraphPlan;
use crate::graph::NodeId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuBranchLifetimeError {
    UnknownResource(NodeId),
    UnknownConsumer { resource: NodeId, consumer: NodeId },
    CachePinUnderflow(NodeId),
    SubmissionUnderflow(NodeId),
    OutputAlreadyConsumed(NodeId),
}

impl std::fmt::Display for GpuBranchLifetimeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for GpuBranchLifetimeError {}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResourceHolds {
    consumers: BTreeSet<NodeId>,
    cache_pins: usize,
    submissions: usize,
    output_hold: bool,
}

/// Explicit last-consumer accounting derived from a deterministic GPU graph plan.
///
/// Each pass contributes at most one consumer hold per physical input resource.
/// Aliased logical nodes resolve to the physical resource they forward. The
/// requested output has an additional host-consumer hold until
/// `mark_output_consumed` is called.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuBranchLifetimeTracker {
    output: NodeId,
    holds: BTreeMap<NodeId, ResourceHolds>,
}

impl GpuBranchLifetimeTracker {
    pub fn from_plan(plan: &GpuGraphPlan) -> Self {
        let physical = |node: NodeId| plan.aliases.get(&node).copied().unwrap_or(node);
        let mut holds = BTreeMap::new();

        for lifetime in &plan.resources {
            holds.insert(
                lifetime.resource,
                ResourceHolds {
                    consumers: BTreeSet::new(),
                    cache_pins: 0,
                    submissions: 0,
                    output_hold: false,
                },
            );
        }

        for pass in &plan.passes {
            let unique_inputs: BTreeSet<NodeId> =
                pass.inputs.iter().copied().map(physical).collect();
            for resource in unique_inputs {
                if let Some(state) = holds.get_mut(&resource) {
                    state.consumers.insert(pass.node);
                }
            }
        }

        let output = physical(plan.output);
        if let Some(state) = holds.get_mut(&output) {
            state.output_hold = true;
        }

        Self { output, holds }
    }

    pub fn output_resource(&self) -> NodeId {
        self.output
    }

    pub fn remaining_consumers(
        &self,
        resource: NodeId,
    ) -> Result<usize, GpuBranchLifetimeError> {
        self.holds
            .get(&resource)
            .map(|state| state.consumers.len())
            .ok_or(GpuBranchLifetimeError::UnknownResource(resource))
    }

    pub fn acquire_cache_pin(
        &mut self,
        resource: NodeId,
    ) -> Result<(), GpuBranchLifetimeError> {
        let state = self
            .holds
            .get_mut(&resource)
            .ok_or(GpuBranchLifetimeError::UnknownResource(resource))?;
        state.cache_pins = state.cache_pins.saturating_add(1);
        Ok(())
    }

    pub fn release_cache_pin(
        &mut self,
        resource: NodeId,
    ) -> Result<(), GpuBranchLifetimeError> {
        let state = self
            .holds
            .get_mut(&resource)
            .ok_or(GpuBranchLifetimeError::UnknownResource(resource))?;
        if state.cache_pins == 0 {
            return Err(GpuBranchLifetimeError::CachePinUnderflow(resource));
        }
        state.cache_pins -= 1;
        Ok(())
    }

    pub fn register_submission(
        &mut self,
        resource: NodeId,
    ) -> Result<(), GpuBranchLifetimeError> {
        let state = self
            .holds
            .get_mut(&resource)
            .ok_or(GpuBranchLifetimeError::UnknownResource(resource))?;
        state.submissions = state.submissions.saturating_add(1);
        Ok(())
    }

    pub fn complete_submission(
        &mut self,
        resource: NodeId,
    ) -> Result<(), GpuBranchLifetimeError> {
        let state = self
            .holds
            .get_mut(&resource)
            .ok_or(GpuBranchLifetimeError::UnknownResource(resource))?;
        if state.submissions == 0 {
            return Err(GpuBranchLifetimeError::SubmissionUnderflow(resource));
        }
        state.submissions -= 1;
        Ok(())
    }

    pub fn complete_consumer(
        &mut self,
        resource: NodeId,
        consumer: NodeId,
    ) -> Result<(), GpuBranchLifetimeError> {
        let state = self
            .holds
            .get_mut(&resource)
            .ok_or(GpuBranchLifetimeError::UnknownResource(resource))?;
        if !state.consumers.remove(&consumer) {
            return Err(GpuBranchLifetimeError::UnknownConsumer { resource, consumer });
        }
        Ok(())
    }

    pub fn mark_output_consumed(&mut self) -> Result<(), GpuBranchLifetimeError> {
        let state = self
            .holds
            .get_mut(&self.output)
            .ok_or(GpuBranchLifetimeError::UnknownResource(self.output))?;
        if !state.output_hold {
            return Err(GpuBranchLifetimeError::OutputAlreadyConsumed(self.output));
        }
        state.output_hold = false;
        Ok(())
    }

    /// True only when graph consumers, cache pins, submissions and host output
    /// ownership have all released the physical resource.
    pub fn can_retire(&self, resource: NodeId) -> Result<bool, GpuBranchLifetimeError> {
        let state = self
            .holds
            .get(&resource)
            .ok_or(GpuBranchLifetimeError::UnknownResource(resource))?;
        Ok(state.consumers.is_empty()
            && state.cache_pins == 0
            && state.submissions == 0
            && !state.output_hold)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gpu_graph::{GpuGraphPlan, NodeExecution},
        graph::{Node, ProcessingGraph, Roi, RoiHalo},
    };
    use std::collections::BTreeSet;

    fn roi() -> Roi {
        Roi {
            x: 0,
            y: 0,
            width: 8,
            height: 8,
            scale_milli: 1000,
        }
    }

    fn insert(graph: &mut ProcessingGraph, id: u64, inputs: &[u64], operation: &str) {
        graph
            .insert(Node {
                id: NodeId(id),
                inputs: inputs.iter().copied().map(NodeId).collect(),
                operation: operation.into(),
                parameter_fingerprint: [id as u8; 32],
                algorithm_version: 1,
                enabled: true,
                input_halo: RoiHalo::default(),
            })
            .unwrap();
    }

    fn branch_plan() -> GpuGraphPlan {
        let mut graph = ProcessingGraph::default();
        insert(&mut graph, 1, &[], "source");
        insert(&mut graph, 2, &[1], "exposure");
        insert(&mut graph, 3, &[2], "exposure");
        insert(&mut graph, 4, &[2], "exposure");
        insert(&mut graph, 5, &[3, 4], "cpu-join");
        GpuGraphPlan::compile(&graph, NodeId(5), roi(), &BTreeSet::from(["exposure".into()]))
            .unwrap()
    }

    #[test]
    fn shared_intermediate_waits_for_both_branch_consumers() {
        let plan = branch_plan();
        assert_eq!(plan.passes[2].execution, NodeExecution::Gpu);
        assert_eq!(plan.passes[3].execution, NodeExecution::Gpu);

        let mut tracker = GpuBranchLifetimeTracker::from_plan(&plan);
        let shared = NodeId(2);
        assert_eq!(tracker.remaining_consumers(shared).unwrap(), 2);

        tracker.acquire_cache_pin(shared).unwrap();
        tracker.register_submission(shared).unwrap();
        tracker.complete_consumer(shared, NodeId(3)).unwrap();
        tracker.complete_submission(shared).unwrap();
        tracker.release_cache_pin(shared).unwrap();

        assert!(!tracker.can_retire(shared).unwrap());
        tracker.complete_consumer(shared, NodeId(4)).unwrap();
        assert!(tracker.can_retire(shared).unwrap());
    }

    #[test]
    fn output_hold_prevents_retirement_until_host_consumes_result() {
        let mut tracker = GpuBranchLifetimeTracker::from_plan(&branch_plan());
        let output = tracker.output_resource();
        assert!(!tracker.can_retire(output).unwrap());
        tracker.mark_output_consumed().unwrap();
        assert!(tracker.can_retire(output).unwrap());
        assert_eq!(
            tracker.mark_output_consumed(),
            Err(GpuBranchLifetimeError::OutputAlreadyConsumed(output))
        );
    }

    #[test]
    fn duplicate_consumer_completion_is_rejected() {
        let mut tracker = GpuBranchLifetimeTracker::from_plan(&branch_plan());
        let shared = NodeId(2);
        tracker.complete_consumer(shared, NodeId(3)).unwrap();
        assert_eq!(
            tracker.complete_consumer(shared, NodeId(3)),
            Err(GpuBranchLifetimeError::UnknownConsumer {
                resource: shared,
                consumer: NodeId(3),
            })
        );
    }

    #[test]
    fn cache_and_submission_underflow_are_rejected() {
        let mut tracker = GpuBranchLifetimeTracker::from_plan(&branch_plan());
        let shared = NodeId(2);
        assert_eq!(
            tracker.release_cache_pin(shared),
            Err(GpuBranchLifetimeError::CachePinUnderflow(shared))
        );
        assert_eq!(
            tracker.complete_submission(shared),
            Err(GpuBranchLifetimeError::SubmissionUnderflow(shared))
        );
    }
}
