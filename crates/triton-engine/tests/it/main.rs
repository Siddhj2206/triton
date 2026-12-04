//! Every integration test of `triton-engine` in one binary: one link instead of one per file.

mod bench_scroll;
mod headless;
mod layout_and_draw;
mod motion;
mod platform_seams;
mod retained_layout;
mod retained_layout_fuzz;
mod shell_requests;
mod vector_render;
