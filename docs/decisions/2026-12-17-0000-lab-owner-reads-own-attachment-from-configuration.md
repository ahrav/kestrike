# 2026-12-17. In the first milestone a lab owner reads its own attachment from its configuration (`LabListing`, built by `Config::listing` in `crates/kestrike/src/host/config.rs`), in place of a control plane's listing.

The listing names the configuration's `attachment` for its own volume and nothing else, makes no call and never changes. Reason: the control plane's listing for the owner is the later milestone's work, and the volume is attached to both owner hosts from the start. Limit: no run under it is evidence that a control plane reports the loss of an attachment, or for the detector.
