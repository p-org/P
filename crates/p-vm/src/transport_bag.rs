//! Opt-in safety-only `UnorderedBag` transport mode aligning with `PLean .bag` semantics
//! (Specialist `W4-D`).

/// Transport ordering semantics for P message delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransportMode {
    /// Standard P receiver-FIFO delivery per actor inbox.
    #[default]
    ReceiverFifo,
    /// Opt-in safety-only unordered bag delivery (any non-deferred inbox message may be delivered
    /// next; disables receiver-FIFO POR assumptions and matches `PLean .bag`).
    UnorderedBag,
}
