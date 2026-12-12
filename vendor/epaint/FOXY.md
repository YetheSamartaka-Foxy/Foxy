# Foxy epaint patch

The base is the published epaint 0.38.0 package at revision
`21a8dcf42b84f2e8cbdcfd8b2b414488535d0d67`. It carries the bidirectional text
patch from the egui 0.37.0 backport at revision
`f7e89e23a1639cc4fdf232edd6f9270f167711e5`, including its `unicode-bidi`
dependency.

Foxy preserves each character's logical metadata for text editing and
AccessKit, including marks that share a shaped RTL cluster with a base letter.

Validate rendering order, wrapped rows, caret positions, and AccessKit values
with `cargo test --locked -p Foxy --bin Foxy accesskit_audit::rtl`.
See [egui PR 8577](https://github.com/emilk/egui/pull/8577) and the
[0.37.0 backport](https://github.com/richerfu/egui/commit/f7e89e23a1639cc4fdf232edd6f9270f167711e5).
