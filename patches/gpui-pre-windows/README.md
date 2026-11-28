# gpui-pre-windows 0.3.14, patched

This is the crates.io package `gpui-pre-windows` **0.3.14** (the GPUI Windows backend pinned by
`gpui-kit =0.11.0`), used through `[patch.crates-io]` in the root `Cargo.toml`.

The only change is in `src/direct_write.rs`, in the `DrawGlyphRun` callback, marked
"vSoundboard patch": right-to-left runs (odd `bidiLevel`) are placed from the run's right edge,
so Arabic and Hebrew sound names don't read backwards. Against upstream 0.3.14:

```diff
@@ after `let cluster_map = ...` @@
+            // vSoundboard patch: DirectWrite hands runs over in visual order, but the glyphs of a
+            // right-to-left run (odd bidi level) in logical order, drawn leftwards from the run's
+            // right edge. Place them from that edge so Arabic and Hebrew don't read backwards.
+            let rtl = glyphrun.bidiLevel % 2 == 1;
+            let run_start = context.width;
+            let run_advance: f32 = glyph_advances.iter().sum();
             let cluster_analyzer = ClusterAnalyzer::new(cluster_map, glyph_count);
@@ inside the per-glyph loop, after `let this_glyph_idx = ...` @@
+                    let offset = glyph_offsets[this_glyph_idx].advanceOffset;
+                    let x = if rtl {
+                        // `context.width - run_start` is the advance of the glyphs before this one.
+                        run_start + run_advance
+                            - (context.width - run_start)
+                            - glyph_advances[this_glyph_idx]
+                            - offset
+                    } else {
+                        context.width + offset
+                    };
@@ in the glyph's position @@
-                            px(context.width + glyph_offsets[this_glyph_idx].advanceOffset),
+                            px(x),
```

When `gpui-kit` moves to another GPUI version: copy that version of `gpui-pre-windows` from
`~/.cargo/registry/src/*/`, drop its `Cargo.toml.orig` and `.cargo-ok`, re-apply the change above
(or drop this patch if upstream fixed it), and update the version here and in the root
`Cargo.toml`.
