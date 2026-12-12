//! Microbenchmark of the scroll frame pipeline: how much CPU work does one
//! scroll frame cost in a realistic list panel?
use std::time::Instant;

use triton_engine::{Element, FontSpec, HeadlessSession, Rgba, col, row, text};

#[derive(Debug, Clone, PartialEq)]
enum Msg {}

fn list_panel(rows: usize) -> impl Fn(&mut triton_engine::ViewContext<'_>) -> Element<Msg> {
    move |_ctx| {
        let mut list = col().id("scroll").w(380.0).h(600.0).scroll_y().clip();
        for i in 0..rows {
            let mut rowel = row()
                .w(380.0)
                .h(56.0)
                .p(8.0)
                .gap(12.0)
                .bg(Rgba::from_rgba(0.2, 0.2, 0.25, 1.0))
                .rounded(16.0);
            rowel = rowel.child(
                col()
                    .gap(2.0)
                    .child(text(
                        format!("Row title {i}"),
                        FontSpec::ui(15.0),
                        Rgba::WHITE,
                    ))
                    .child(text(
                        "Subtitle line of some length",
                        FontSpec::ui(12.0),
                        Rgba::from_rgba(0.7, 0.7, 0.7, 1.0),
                    )),
            );
            list = list.child(rowel);
        }
        col().w(400.0).h(640.0).p(10.0).child(list)
    }
}

#[test]
#[ignore = "benchmark: run with `cargo test --release -p triton-engine --test bench_scroll -- --ignored --nocapture`"]
fn bench_scroll_frame_cost() {
    let rows: usize = std::env::var("ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(80);
    let mut session = HeadlessSession::<Msg>::new((400.0, 640.0), 2.0);

    // Warm-up frame.
    session.render(list_panel(rows));

    // Time: dispatch scroll + full frame rebuild, 60 iterations.
    let mut total_dispatch = std::time::Duration::ZERO;
    let mut total_render = std::time::Duration::ZERO;
    let mut total_diff = std::time::Duration::ZERO;
    let iters = 60;
    for i in 0..iters {
        let t0 = Instant::now();
        let _ = session.scroll_key("scroll", 8.0);
        total_dispatch += t0.elapsed();

        let t1 = Instant::now();
        session.render(list_panel(rows));
        total_render += t1.elapsed();

        // diff_bounds cost is inside neither above; measure separately.
        let t2 = Instant::now();
        let dl = session.draw_list().clone();
        let _d = dl.diff_bounds(&dl);
        total_diff += t2.elapsed();
        let _ = i;
    }
    eprintln!(
        "rows={rows} iters={iters}\n  dispatch(scroll event): {:?}\n  render(view+layout+paint): {:?}\n  diff_bounds clone+diff: {:?}\n  per-frame total: {:?}",
        total_dispatch / iters,
        total_render / iters,
        total_diff / iters,
        (total_dispatch + total_render) / iters,
    );
    eprintln!("draw_list batches: {}", session.draw_list().batches.len());
}
