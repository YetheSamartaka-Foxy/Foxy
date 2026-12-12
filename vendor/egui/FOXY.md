# Foxy egui patch

This crate uses the published egui 0.38.0 source from upstream revision
`21a8dcf42b84f2e8cbdcfd8b2b414488535d0d67`.

Two files carry changes from the [egui 0.37.0 bidirectional text backport](https://github.com/richerfu/egui/commit/f7e89e23a1639cc4fdf232edd6f9270f167711e5).

- `src/text_selection/visuals.rs` uses the patched epaint's `Row::x_ranges` to
  paint disjoint text selections and IME underlines.
- `src/text_selection/text_cursor_state.rs` bounds the cursor index before
  moving to the preceding word.
