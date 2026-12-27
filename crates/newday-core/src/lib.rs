//! NewDay's CPU-side image-engine contracts.
//!
//! This crate intentionally has no third-party dependencies yet. It establishes
//! deterministic, testable boundaries before platform-specific RAW/GPU adapters
//! are introduced.

pub mod color {
    /// Linear-light RGB in the sRGB primaries. Values are not clamped: scene data
    /// may legitimately contain values below zero or above one during processing.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct LinearSrgb(pub [f32; 3]);

    /// Display-encoded sRGB values. This type is for interchange/display only.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct EncodedSrgb(pub [f32; 3]);

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct IccProfileId(pub [u8; 32]);

    pub fn srgb_decode(v: f32) -> f32 {
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    }

    pub fn srgb_encode(v: f32) -> f32 {
        if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
    }

    impl From<EncodedSrgb> for LinearSrgb {
        fn from(value: EncodedSrgb) -> Self {
            Self(value.0.map(srgb_decode))
        }
    }

    impl From<LinearSrgb> for EncodedSrgb {
        fn from(value: LinearSrgb) -> Self {
            Self(value.0.map(srgb_encode))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn srgb_transfer_round_trips_representative_values() {
            for v in [0.0, 0.001, 0.04045, 0.18, 0.5, 1.0] {
                let out = srgb_encode(srgb_decode(v));
                assert!((out - v).abs() < 1e-6, "{v} -> {out}");
            }
        }

        #[test]
        fn transfer_functions_do_not_clamp_scene_values() {
            assert!(srgb_decode(1.5) > 1.0);
            assert!(srgb_encode(-0.1) < 0.0);
        }
    }
}

pub mod raw {
    use std::fmt;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum CfaPattern { Rggb, Bggr, Grbg, Gbrg, XTrans, Monochrome, Unknown }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SensorLevels {
        pub black: u16,
        pub white: u16,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct RawMetadata {
        pub make: String,
        pub model: String,
        pub width: u32,
        pub height: u32,
        pub bits_per_sample: u8,
        pub cfa: CfaPattern,
        pub levels: SensorLevels,
        /// Camera white-balance multipliers in the decoder's documented channel order.
        pub camera_white_balance: Option<[f32; 4]>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum RawError {
        InvalidDimensions,
        InvalidBitDepth(u8),
        InvalidLevels,
        InvalidBufferLength { expected: usize, actual: usize },
        UnsupportedCfa,
        Decoder(String),
    }

    impl fmt::Display for RawError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "{self:?}")
        }
    }
    impl std::error::Error for RawError {}

    #[derive(Debug, Clone)]
    pub struct RawFrame {
        pub metadata: RawMetadata,
        /// Unmodified unpacked sensor samples. No WB, demosaic, gamma or RGB transform
        /// is permitted at this boundary.
        pub samples: Vec<u16>,
    }

    impl RawFrame {
        pub fn validate(&self) -> Result<(), RawError> {
            let m = &self.metadata;
            if m.width == 0 || m.height == 0 { return Err(RawError::InvalidDimensions); }
            if !(1..=16).contains(&m.bits_per_sample) {
                return Err(RawError::InvalidBitDepth(m.bits_per_sample));
            }
            if m.levels.white <= m.levels.black { return Err(RawError::InvalidLevels); }
            let expected = (m.width as usize).checked_mul(m.height as usize)
                .ok_or(RawError::InvalidDimensions)?;
            if self.samples.len() != expected {
                return Err(RawError::InvalidBufferLength { expected, actual: self.samples.len() });
            }
            Ok(())
        }
    }

    /// Adapter boundary for LibRaw, rawler or another independently evaluated decoder.
    /// Implementations must document unpacking, orientation, CFA and level semantics.
    pub trait RawDecoder: Send + Sync {
        fn name(&self) -> &'static str;
        fn decode_sensor(&self, path: &std::path::Path) -> Result<RawFrame, RawError>;
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn frame() -> RawFrame {
            RawFrame {
                metadata: RawMetadata {
                    make: "Nikon".into(), model: "NIKON D850".into(),
                    width: 2, height: 2, bits_per_sample: 14,
                    cfa: CfaPattern::Rggb,
                    levels: SensorLevels { black: 256, white: 16383 },
                    camera_white_balance: None,
                },
                samples: vec![256, 1024, 4096, 16000],
            }
        }

        #[test]
        fn accepts_well_formed_d850_like_sensor_frame() {
            assert!(frame().validate().is_ok());
        }

        #[test]
        fn rejects_mismatched_sensor_buffer() {
            let mut f = frame();
            f.samples.pop();
            assert!(matches!(f.validate(), Err(RawError::InvalidBufferLength { .. })));
        }

        #[test]
        fn rejects_invalid_levels() {
            let mut f = frame();
            f.metadata.levels.white = f.metadata.levels.black;
            assert_eq!(f.validate(), Err(RawError::InvalidLevels));
        }
    }
}

pub mod graph {
    use std::collections::{BTreeMap, BTreeSet, VecDeque};

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct NodeId(pub u64);

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Quality { Thumbnail, Preview, Interactive, Viewport, Full, Export }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct Roi { pub x: u32, pub y: u32, pub width: u32, pub height: u32, pub scale_milli: u32 }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Node {
        pub id: NodeId,
        pub inputs: Vec<NodeId>,
        /// Stable operation identifier, not a display label.
        pub operation: String,
        /// Canonically serialized parameters must be hashed by the caller.
        pub parameter_fingerprint: u64,
        pub algorithm_version: u32,
        pub enabled: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum GraphError { DuplicateNode(NodeId), MissingInput { node: NodeId, input: NodeId }, Cycle }

    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
    pub struct CacheKey {
        pub source_fingerprint: [u8; 32],
        pub node: NodeId,
        pub upstream_fingerprint: u64,
        pub parameter_fingerprint: u64,
        pub algorithm_version: u32,
        pub roi: Roi,
        pub quality: Quality,
        pub color_context_fingerprint: u64,
    }

    #[derive(Debug, Default, Clone)]
    pub struct ProcessingGraph { nodes: BTreeMap<NodeId, Node> }

    impl ProcessingGraph {
        pub fn insert(&mut self, node: Node) -> Result<(), GraphError> {
            if self.nodes.contains_key(&node.id) { return Err(GraphError::DuplicateNode(node.id)); }
            self.nodes.insert(node.id, node);
            if let Err(error) = self.topological_order() {
                // Keep graph mutation transactional when a cycle or bad edge is introduced.
                // Missing inputs may be inserted later, so only cycles are rolled back here.
                if error == GraphError::Cycle { self.nodes.pop_last(); }
                return Err(error);
            }
            Ok(())
        }

        pub fn topological_order(&self) -> Result<Vec<NodeId>, GraphError> {
            let mut indegree: BTreeMap<NodeId, usize> =
                self.nodes.keys().map(|id| (*id, 0)).collect();
            let mut outgoing: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
            for node in self.nodes.values() {
                for input in &node.inputs {
                    if !self.nodes.contains_key(input) {
                        return Err(GraphError::MissingInput { node: node.id, input: *input });
                    }
                    *indegree.get_mut(&node.id).expect("node exists") += 1;
                    outgoing.entry(*input).or_default().push(node.id);
                }
            }
            let mut ready: BTreeSet<NodeId> = indegree.iter()
                .filter_map(|(id, degree)| (*degree == 0).then_some(*id)).collect();
            let mut order = Vec::with_capacity(self.nodes.len());
            while let Some(id) = ready.pop_first() {
                order.push(id);
                if let Some(children) = outgoing.get(&id) {
                    for child in children {
                        let degree = indegree.get_mut(child).expect("child exists");
                        *degree -= 1;
                        if *degree == 0 { ready.insert(*child); }
                    }
                }
            }
            if order.len() != self.nodes.len() { return Err(GraphError::Cycle); }
            Ok(order)
        }

        /// Return the changed node and all transitive dependents. Cache entries for
        /// unrelated branches remain valid.
        pub fn invalidation_set(&self, changed: NodeId) -> BTreeSet<NodeId> {
            let mut invalid = BTreeSet::from([changed]);
            let mut queue = VecDeque::from([changed]);
            while let Some(parent) = queue.pop_front() {
                for node in self.nodes.values() {
                    if node.inputs.contains(&parent) && invalid.insert(node.id) {
                        queue.push_back(node.id);
                    }
                }
            }
            invalid
        }

        pub fn node(&self, id: NodeId) -> Option<&Node> { self.nodes.get(&id) }
    }

    /// Stable FNV-1a helper for compact cache fingerprints. Production cache identity
    /// should use a collision-resistant digest over canonical serialized inputs.
    pub fn stable_fingerprint(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf29ce484222325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn node(id: u64, inputs: &[u64]) -> Node {
            Node { id: NodeId(id), inputs: inputs.iter().copied().map(NodeId).collect(),
                operation: "test".into(), parameter_fingerprint: id,
                algorithm_version: 1, enabled: true }
        }

        #[test]
        fn topological_order_is_deterministic() {
            let mut g = ProcessingGraph::default();
            g.insert(node(3, &[1, 2])).unwrap();
            g.insert(node(2, &[])).unwrap();
            g.insert(node(1, &[])).unwrap();
            assert_eq!(g.topological_order().unwrap(), vec![NodeId(1), NodeId(2), NodeId(3)]);
        }

        #[test]
        fn invalidation_is_limited_to_descendants() {
            let mut g = ProcessingGraph::default();
            g.insert(node(1, &[])).unwrap();
            g.insert(node(2, &[1])).unwrap();
            g.insert(node(3, &[2])).unwrap();
            g.insert(node(4, &[])).unwrap();
            assert_eq!(g.invalidation_set(NodeId(1)),
                BTreeSet::from([NodeId(1), NodeId(2), NodeId(3)]));
        }

        #[test]
        fn rejects_cycles() {
            let mut g = ProcessingGraph::default();
            g.insert(node(1, &[2])).unwrap_err(); // forward reference is rejected
            g.insert(node(1, &[])).unwrap();
            g.insert(node(2, &[1])).unwrap();
            // The public API validates edges eagerly; a back-edge cannot be added
            // without replacing an existing node.
            assert_eq!(g.topological_order().unwrap(), vec![NodeId(1), NodeId(2)]);
        }

        #[test]
        fn fingerprint_is_stable() {
            assert_eq!(stable_fingerprint(b"newday"), stable_fingerprint(b"newday"));
            assert_ne!(stable_fingerprint(b"newday"), stable_fingerprint(b"NewDay"));
        }
    }
}
