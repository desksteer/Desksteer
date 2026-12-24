//! The loop's own time: the scenario "full" (three turns, four actions, then done) against the fake Driver and a
//! fake endpoint that answers at once. No model, no desktop and no network: what is left is the time the client
//! itself adds, and the fake Driver's (a Python process, slower than a real one at a read of this size).
//!
//! Not part of the ordinary test run: `cargo test --release --test speed -- --ignored --nocapture`.

mod common;

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    values[values.len() / 2]
}

#[test]
#[ignore]
fn the_loops_own_time() {
    const RUNS: usize = 20;
    let (mut wall, mut first, mut read, mut token, mut reply, mut between) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for _ in 0..RUNS {
        let ran = common::run_scenario("full");
        let r = &ran.result;
        assert_eq!((r.stop.as_str(), r.n_turns), ("done", 3));
        let turns: Vec<(f64, f64, f64)> = r.turns.iter().map(|t| (t.num_at("read_ms").unwrap(), t.num_at("first_token_ms").unwrap(), t.num_at("end_ms").unwrap())).collect();
        let in_turns: f64 = turns.iter().map(|(read, _, end)| read + end).sum();
        wall.push(r.wall_ms);
        first.push(r.first_action_ms.unwrap());
        for (r_ms, t_ms, e_ms) in &turns {
            read.push(*r_ms);
            token.push(*t_ms);
            reply.push(*e_ms);
        }
        // what is neither a read nor a reply: the pause after a turn and the look at the list of windows
        between.push((r.wall_ms - in_turns) / (turns.len() - 1) as f64);
    }
    println!("runs {RUNS}, scenario full (3 turns, 4 actions), medians in ms");
    println!("task {:.0} | first action {:.0}", median(&mut wall), median(&mut first));
    println!("per turn: read {:.0} | first token {:.0} | reply with its actions {:.0} | between turns {:.0}", median(&mut read), median(&mut token), median(&mut reply), median(&mut between));
}

/// The same clock for a request that is one command ([`desksteer::instant`]): one read, the command, no request.
#[test]
#[ignore]
fn an_instant_commands_own_time() {
    use desksteer::agent_loop::{run_task_with, Hooks};
    const RUNS: usize = 20;
    let policy = desksteer::policy::policy_for("com.apple.calculator");
    let line = desksteer::instant::line("scroll down", &policy).unwrap();
    let (mut wall, mut first) = (Vec::new(), Vec::new());
    for _ in 0..RUNS {
        let log = common::log_file("speed-instant");
        let endpoint = common::Endpoint::serve(Vec::new());
        let mut drv = common::fake_driver(&log);
        let mut win = common::window_of(&mut drv, None);
        let mut eng = common::engine(&endpoint);
        let hooks = Hooks { instant: Some(line.clone()), ..Hooks::default() };
        let r = run_task_with(&mut eng, &mut drv, &mut win, &policy, "scroll down", None, &mut |_, _| {}, &|| false, None, hooks).unwrap();
        drv.close();
        let _ = std::fs::remove_file(&log);
        assert_eq!((r.stop.as_str(), r.n_turns, endpoint.requests().len()), ("done", 1, 0));
        wall.push(r.wall_ms);
        first.push(r.first_action_ms.unwrap());
    }
    println!("runs {RUNS}, instant \"scroll down\" (1 turn, no request), medians in ms");
    println!("task {:.1} | first action {:.1}", median(&mut wall), median(&mut first));
}
