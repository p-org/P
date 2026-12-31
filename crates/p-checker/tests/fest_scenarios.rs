//! Comprehensive integration tests for Fest timeline representations, MinHash novelty corpus,
//! `ScenarioComplianceObserver`, `FeedbackPctEngine` (`--sch-feedbackpct`), and cross-test-case
//! `merge-scenario-coverage`.

use std::path::PathBuf;
use std::sync::Arc;

use p_checker::fest::merge::{merge_scenario_reports, render_merged_json, render_merged_text};
use p_checker::fest::minhash::{MinHashSignature, NoveltyCorpus};
use p_checker::fest::scenarios::ScenarioComplianceObserver;
use p_checker::fest::steering::{FeedbackPctConfig, FeedbackPctEngine};
use p_checker::fest::timelines::{
    TimelineBuilder, TimelineEvent, TimelineEventKind, TimelineFeatureSet,
};
use p_checker::fest::{
    SCENARIO_COVERAGE_VERSION, ScenarioCoverageReport, ScenarioEntry, TimelineRepr,
};
use p_ir::LowerOptions;
use p_span::SourceMap;
use p_vm::code::Code;
use p_vm::compile::compile_program;
use p_vm::{ActionKind, ForeignRegistry, MachineInstanceId, SendTarget, TransitionMeta};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn compile_files(files: &[(&str, String)]) -> Arc<Code> {
    let mut sm = SourceMap::new();
    let mut parsed_files = Vec::with_capacity(files.len());
    for (name, src) in files {
        let fid = sm.add_file(*name, src);
        let parsed = p_syntax::parse(fid, src);
        assert!(
            parsed.errors.is_empty(),
            "parse errors in {name}: {:?}",
            parsed.errors
        );
        parsed_files.push(parsed.file);
    }
    let (program, sema_diag) = p_sema::analyze(&sm, &parsed_files, false);
    assert!(
        !sema_diag.has_errors(),
        "sema errors: {:?}",
        sema_diag.diagnostics
    );
    let (core, ir_diag) = p_ir::lower(&program, &LowerOptions::default());
    assert!(
        !ir_diag.has_errors(),
        "ir errors: {:?}",
        ir_diag.diagnostics
    );
    compile_program(&core).expect("bytecode compilation failed")
}

fn compile_src(src: &str) -> Arc<Code> {
    compile_files(&[("test.p", src.to_string())])
}

fn compile_client_server_with_scenarios() -> Arc<Code> {
    let root = repo_root();
    let rel_paths = [
        "Tutorial/1_ClientServer/PSpec/BankBalanceCorrect.p",
        "Tutorial/1_ClientServer/PSrc/AbstractBankServer.p",
        "Tutorial/1_ClientServer/PSrc/Client.p",
        "Tutorial/1_ClientServer/PSrc/ClientServerModules.p",
        "Tutorial/1_ClientServer/PSrc/Server.p",
        "Tutorial/1_ClientServer/PTst/TestDriver.p",
        "Tutorial/1_ClientServer/PTst/Testscript.p",
        "eval/fest-scenario-coverage/scenarios/ClientServer/Scenarios.p",
    ];
    let loaded: Vec<(&str, String)> = rel_paths
        .iter()
        .map(|rel| {
            let full = root.join(rel);
            let content = std::fs::read_to_string(&full)
                .unwrap_or_else(|e| panic!("failed to read {}: {e}", full.display()));
            (*rel, content)
        })
        .collect();
    compile_files(&loaded)
}

fn run_steps(repr: TimelineRepr, steps: &[TransitionMeta]) -> TimelineFeatureSet {
    let mut builder = TimelineBuilder::new(repr);
    for (idx, meta) in steps.iter().enumerate() {
        builder.on_step(idx, meta);
    }
    builder.finish()
}

// ============================================================================
// 1. All 4 Fest Timeline Representations (Pairwise, KGram, Causal, Hybrid)
// ============================================================================

#[test]
fn all_four_timeline_reprs_are_deterministic_and_respect_order_and_causality() {
    let a = MachineInstanceId(1);
    let b = MachineInstanceId(2);
    let srv = MachineInstanceId(3);

    // Independent concurrent steps on actor A and actor B (no causal edges between A and B).
    let step_a = TransitionMeta {
        actor: a,
        kind: ActionKind::Deliver {
            sender: None,
            receiver: a,
            event_id: 10,
        },
        sends: Vec::new(),
        created: Vec::new(),
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    let step_b = TransitionMeta {
        actor: b,
        kind: ActionKind::Deliver {
            sender: None,
            receiver: b,
            event_id: 20,
        },
        sends: Vec::new(),
        created: Vec::new(),
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };

    let trace_ab = [step_a.clone(), step_b.clone()];
    let trace_ba = [step_b.clone(), step_a.clone()];

    // Identical traces produce identical features & fingerprints across all 4 representations.
    for repr in [
        TimelineRepr::Pairwise,
        TimelineRepr::KGram { k: 3 },
        TimelineRepr::Causal,
        TimelineRepr::Hybrid,
    ] {
        let f1 = run_steps(repr, &trace_ab);
        let f2 = run_steps(repr, &trace_ab);
        assert_eq!(f1, f2, "identical trace mismatch for {repr:?}");
        assert_eq!(
            f1.timeline_fingerprint(),
            f2.timeline_fingerprint(),
            "fingerprint mismatch for {repr:?}"
        );
        assert!(!f1.is_empty());
    }

    // Reordering concurrent events changes Pairwise, KGram, and Hybrid (which includes Pairwise)...
    assert_ne!(
        run_steps(TimelineRepr::Pairwise, &trace_ab).timeline_fingerprint(),
        run_steps(TimelineRepr::Pairwise, &trace_ba).timeline_fingerprint()
    );
    assert_ne!(
        run_steps(TimelineRepr::KGram { k: 3 }, &trace_ab).timeline_fingerprint(),
        run_steps(TimelineRepr::KGram { k: 3 }, &trace_ba).timeline_fingerprint()
    );
    assert_ne!(
        run_steps(TimelineRepr::Hybrid, &trace_ab).timeline_fingerprint(),
        run_steps(TimelineRepr::Hybrid, &trace_ba).timeline_fingerprint()
    );

    // ...while a purely causal-preserving swap of independent actors has the EXACT SAME Causal
    // feature set and fingerprint!
    let causal_ab = run_steps(TimelineRepr::Causal, &trace_ab);
    let causal_ba = run_steps(TimelineRepr::Causal, &trace_ba);
    assert_eq!(causal_ab, causal_ba);
    assert_eq!(
        causal_ab.timeline_fingerprint(),
        causal_ba.timeline_fingerprint()
    );

    // Causal-reversing swap: A and B both send to Server, and Server delivers A's message before
    // B's vs B's before A's. Both Causal and Hybrid MUST distinguish this!
    let send_a = TransitionMeta {
        actor: a,
        kind: ActionKind::Control,
        sends: vec![SendTarget {
            receiver: srv,
            event_id: 100,
        }],
        created: Vec::new(),
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    let send_b = TransitionMeta {
        actor: b,
        kind: ActionKind::Control,
        sends: vec![SendTarget {
            receiver: srv,
            event_id: 200,
        }],
        created: Vec::new(),
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    let deliver_a = TransitionMeta {
        actor: srv,
        kind: ActionKind::Deliver {
            sender: Some(a),
            receiver: srv,
            event_id: 100,
        },
        sends: Vec::new(),
        created: Vec::new(),
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    let deliver_b = TransitionMeta {
        actor: srv,
        kind: ActionKind::Deliver {
            sender: Some(b),
            receiver: srv,
            event_id: 200,
        },
        sends: Vec::new(),
        created: Vec::new(),
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };

    let srv_ab = [
        send_a.clone(),
        send_b.clone(),
        deliver_a.clone(),
        deliver_b.clone(),
    ];
    let srv_ba = [
        send_a.clone(),
        send_b.clone(),
        deliver_b.clone(),
        deliver_a.clone(),
    ];
    assert_ne!(
        run_steps(TimelineRepr::Causal, &srv_ab).timeline_fingerprint(),
        run_steps(TimelineRepr::Causal, &srv_ba).timeline_fingerprint(),
        "causal-reversing delivery order on Server must produce distinct Causal fingerprints"
    );
    assert_ne!(
        run_steps(TimelineRepr::Hybrid, &srv_ab).timeline_fingerprint(),
        run_steps(TimelineRepr::Hybrid, &srv_ba).timeline_fingerprint(),
        "causal-reversing delivery order on Server must produce distinct Hybrid fingerprints"
    );

    // Causal-preserving swap of only the independent sends before the same delivery order on Server
    // keeps Causal identical!
    let srv_ab_swapped_sends = [send_b, send_a, deliver_a, deliver_b];
    assert_eq!(
        run_steps(TimelineRepr::Causal, &srv_ab).timeline_fingerprint(),
        run_steps(TimelineRepr::Causal, &srv_ab_swapped_sends).timeline_fingerprint(),
        "swapping independent sends while keeping Server delivery order preserves Causal timeline"
    );

    // Hybrid must combine both Pairwise and Causal features without collision (strict superset of each).
    let pw = run_steps(TimelineRepr::Pairwise, &srv_ab);
    let cs = run_steps(TimelineRepr::Causal, &srv_ab);
    let hy = run_steps(TimelineRepr::Hybrid, &srv_ab);
    assert_eq!(
        hy.len(),
        pw.len() + cs.len(),
        "Hybrid feature bags must be domain-separated with zero collisions"
    );
}

#[test]
fn kgram_distinguishes_sequences_where_pairwise_saturates() {
    let m = MachineInstanceId(1);
    let ev = |id: u32| TimelineEvent {
        actor: m,
        kind: TimelineEventKind::Deliver,
        event_id: Some(id),
        target: None,
        monitor_state: None,
    };
    let build = |repr: TimelineRepr, ids: &[u32]| {
        let mut b = TimelineBuilder::new(repr);
        for &id in ids {
            b.on_event(ev(id));
        }
        b.finish()
    };

    let abba = [1, 2, 2, 1];
    let baab = [2, 1, 1, 2];

    assert_eq!(
        build(TimelineRepr::Pairwise, &abba).timeline_fingerprint(),
        build(TimelineRepr::Pairwise, &baab).timeline_fingerprint()
    );
    assert_ne!(
        build(TimelineRepr::KGram { k: 3 }, &abba).timeline_fingerprint(),
        build(TimelineRepr::KGram { k: 3 }, &baab).timeline_fingerprint()
    );
}

// ============================================================================
// 2. MinHash Accuracy & NoveltyCorpus
// ============================================================================

#[test]
fn minhash_jaccard_accuracy_and_novelty_corpus() {
    // 50% Jaccard overlap: |A| = 300, |B| = 300, |A ∩ B| = 200, |A ∪ B| = 400 -> exact Jaccard = 0.5
    let set_a = TimelineFeatureSet::from_hashes((1..=300).map(|i| i * 0x9E37_79B9).collect());
    let set_b = TimelineFeatureSet::from_hashes((101..=400).map(|i| i * 0x9E37_79B9).collect());
    let set_disjoint =
        TimelineFeatureSet::from_hashes((10_001..=10_300).map(|i| i * 0x9E37_79B9).collect());

    assert!((set_a.exact_jaccard(&set_b) - 0.5).abs() < 1e-12);

    let sig_a = MinHashSignature::from_features(&set_a);
    let sig_b = MinHashSignature::from_features(&set_b);
    let sig_disjoint = MinHashSignature::from_features(&set_disjoint);

    // Identical sets -> exact 1.0
    assert_eq!(sig_a.jaccard_estimate(&sig_a), 1.0);

    // Disjoint sets -> < 0.15
    let est_disjoint = sig_a.jaccard_estimate(&sig_disjoint);
    assert!(
        est_disjoint < 0.15,
        "expected disjoint Jaccard < 0.15, got {est_disjoint}"
    );

    // 50% overlap -> 0.35..=0.65
    let est_half = sig_a.jaccard_estimate(&sig_b);
    assert!(
        (0.35..=0.65).contains(&est_half),
        "expected 50% overlap estimate in 0.35..=0.65, got {est_half}"
    );

    // NoveltyCorpus scores repeated timelines 0.0 and unseen disjoint timelines > 0.5.
    let mut corpus = NoveltyCorpus::new();
    let (new_1, nov_1) = corpus.insert(&set_a);
    assert!(new_1);
    assert_eq!(nov_1, 1.0);

    let (new_repeat, nov_repeat) = corpus.insert(&set_a);
    assert!(!new_repeat);
    assert_eq!(nov_repeat, 0.0);

    let (new_unseen, nov_unseen) = corpus.insert(&set_disjoint);
    assert!(new_unseen);
    assert!(
        nov_unseen > 0.5,
        "expected unseen timeline novelty > 0.5, got {nov_unseen}"
    );
    assert_eq!(corpus.distinct_timelines(), 2);
}

// ============================================================================
// 3. Real P Scenarios (`ScenarioCoverageBasic` + `start cold state` + JSON v1)
// ============================================================================

#[test]
fn scenario_coverage_basic_exact_counts_liveness_exemption_and_v1_json_schema() {
    let path = repo_root()
        .join("Tst/RegressionTests/Feature1SMLevelDecls/Correct/ScenarioCoverageBasic/ScenarioCoverageBasic.p");
    let src = std::fs::read_to_string(&path).expect("failed to read ScenarioCoverageBasic.p");
    let code = compile_files(&[("ScenarioCoverageBasic.p", src)]);

    let cfg = FeedbackPctConfig {
        schedules: 10,
        max_steps: 200,
        max_fair_steps: None,
        seed: 7,
        priority_switch_points: 2,
        timeline_repr: TimelineRepr::Hybrid,
        steering_weight: 2.0,
        ..FeedbackPctConfig::default()
    };

    let outcome = FeedbackPctEngine::run(code, 0, Arc::new(ForeignRegistry::new()), &cfg);
    assert_eq!(
        outcome.bugs_found, 0,
        "NeverCovered scenario must NOT trigger a liveness violation; got {:?}",
        outcome.first_bug_message
    );
    assert_eq!(outcome.schedules_explored, 10);

    let report = &outcome.scenario_report;
    assert_eq!(report.version, SCENARIO_COVERAGE_VERSION);
    assert_eq!(report.scenarios.len(), 2);

    // Deterministic sorted order: NeverCovered, ReadAfterWrite.
    let never = &report.scenarios[0];
    assert_eq!(never.name, "NeverCovered");
    assert!(!never.satisfied);
    assert_eq!(never.satisfying_schedules, 0);
    assert_eq!(never.distinct_satisfying_timelines, 0);
    assert_eq!(never.max_states_visited, 1);
    assert_eq!(never.monitor_states, 2);

    let raw = &report.scenarios[1];
    assert_eq!(raw.name, "ReadAfterWrite");
    assert!(raw.satisfied);
    assert!(raw.satisfying_schedules > 0);
    assert!(raw.distinct_satisfying_timelines >= 1);
    assert_eq!(raw.max_states_visited, 3);
    assert_eq!(raw.monitor_states, 3);

    // Verify exact camelCase v1 JSON schema matching `eval/fest-scenario-coverage/README.md:69-83`.
    let json_val = serde_json::to_value(report).expect("serialize ScenarioCoverageReport");
    let root_obj = json_val.as_object().expect("root must be JSON object");
    assert_eq!(root_obj.get("version").and_then(|v| v.as_u64()), Some(1));
    assert!(root_obj.contains_key("testCase"));
    assert!(!root_obj.contains_key("test_case"));

    let scenarios_arr = root_obj
        .get("scenarios")
        .and_then(|v| v.as_array())
        .expect("scenarios array");
    for item in scenarios_arr {
        let obj = item.as_object().expect("scenario entry object");
        for required_key in [
            "name",
            "satisfied",
            "satisfyingSchedules",
            "distinctSatisfyingTimelines",
            "maxStatesVisited",
            "monitorStates",
        ] {
            assert!(
                obj.contains_key(required_key),
                "missing camelCase key '{required_key}' in {obj:?}"
            );
        }
        assert!(!obj.contains_key("satisfying_schedules"));
        assert!(!obj.contains_key("distinct_satisfying_timelines"));
        assert!(!obj.contains_key("max_states_visited"));
        assert!(!obj.contains_key("monitor_states"));
    }

    // CheckReport conversion populates `scenarios`.
    let check_report = outcome.to_check_report().expect("to_check_report");
    assert!(check_report.ok);
    assert!(check_report.scenarios.is_some());
}

#[test]
fn start_cold_state_without_observed_events_is_not_trivially_satisfied() {
    let src = r#"
        event ePing;
        event eNever;

        machine Server {
            start state Ready {
                on ePing do {}
            }
        }

        machine Main {
            var srv: Server;
            start state Init {
                entry {
                    srv = new Server();
                    send srv, ePing;
                }
            }
        }

        // Starts in a COLD state, observes an event that NEVER happens -> MUST NOT be satisfied!
        scenario StartColdUnobserved observes eNever {
            start cold state Init {
                on eNever goto Done;
            }
            cold state Done {}
        }

        // Starts in a COLD state, observes ePing which DOES happen -> satisfied after observation!
        scenario StartColdObserved observes ePing {
            start cold state Init {
                on ePing do {}
            }
        }
    "#;

    let code = compile_src(src);
    let cfg = FeedbackPctConfig {
        schedules: 5,
        max_steps: 100,
        max_fair_steps: None,
        seed: 1,
        priority_switch_points: 1,
        timeline_repr: TimelineRepr::Pairwise,
        steering_weight: 1.0,
        ..FeedbackPctConfig::default()
    };

    let outcome = FeedbackPctEngine::run(code, 0, Arc::new(ForeignRegistry::new()), &cfg);
    assert_eq!(outcome.bugs_found, 0);

    let unobserved = outcome
        .scenario_report
        .scenarios
        .iter()
        .find(|s| s.name == "StartColdUnobserved")
        .expect("StartColdUnobserved entry");
    assert!(
        !unobserved.satisfied,
        "a `start cold state` scenario with zero observed events must NOT be trivially satisfied"
    );
    assert_eq!(unobserved.satisfying_schedules, 0);
    assert_eq!(unobserved.distinct_satisfying_timelines, 0);
    assert_eq!(unobserved.max_states_visited, 1);
    assert_eq!(unobserved.monitor_states, 2);

    let observed = outcome
        .scenario_report
        .scenarios
        .iter()
        .find(|s| s.name == "StartColdObserved")
        .expect("StartColdObserved entry");
    assert!(
        observed.satisfied,
        "a `start cold state` scenario that observes an event should be satisfied"
    );
    assert_eq!(observed.satisfying_schedules, 5);
    assert_eq!(observed.max_states_visited, 1);
    assert_eq!(observed.monitor_states, 1);
}

// ============================================================================
// 4. Feedback-Guided Steering (`FeedbackPctEngine`) on ClientServer + Scenarios.p
// ============================================================================

#[test]
fn feedback_pct_engine_on_client_server_discovers_timelines_and_scenarios() {
    let code = compile_client_server_with_scenarios();
    let (multi_idx, _) = code
        .plan_by_name("tcMultipleClients")
        .expect("tcMultipleClients test plan");
    let (single_idx, _) = code
        .plan_by_name("tcSingleClient")
        .expect("tcSingleClient test plan");

    let cfg = FeedbackPctConfig {
        schedules: 120,
        max_steps: 2_000,
        max_fair_steps: None,
        seed: 42,
        priority_switch_points: 4,
        timeline_repr: TimelineRepr::Hybrid,
        steering_weight: 2.0,
        ..FeedbackPctConfig::default()
    };

    let multi_out = FeedbackPctEngine::run(
        Arc::clone(&code),
        multi_idx,
        Arc::new(ForeignRegistry::new()),
        &cfg,
    );
    assert_eq!(
        multi_out.bugs_found, 0,
        "ClientServer + Scenarios.p should not fail; got {:?}",
        multi_out.first_bug_message
    );
    assert_eq!(multi_out.schedules_explored, 120);
    assert!(
        multi_out.distinct_timelines > 1,
        "expected multiple distinct timelines on tcMultipleClients, got {}",
        multi_out.distinct_timelines
    );

    let find = |name: &str| {
        multi_out
            .scenario_report
            .scenarios
            .iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("missing scenario '{name}'"))
    };

    // Common scenario must be satisfied across many schedules & timelines.
    let wtr = find("WithdrawThenResponse");
    assert!(wtr.satisfied);
    assert!(wtr.satisfying_schedules > 0);
    assert!(wtr.distinct_satisfying_timelines >= 1);
    assert_eq!(wtr.max_states_visited, 3);
    assert_eq!(wtr.monitor_states, 3);

    // Payload-dependent & rare scenarios should be covered by feedback-guided search.
    assert!(
        find("WithdrawError").satisfied,
        "WithdrawError should be satisfied"
    );
    assert!(
        find("TwoSuccessfulWithdrawals").satisfied,
        "TwoSuccessfulWithdrawals should be satisfied"
    );
    assert!(
        find("ErrorThenSuccess").satisfied,
        "ErrorThenSuccess should be satisfied"
    );

    // Impossible/partial scenario: never satisfied, reached Init -> Dead (2 of 4 states), no bug!
    let impossible = find("ImpossibleRespFirst");
    assert!(!impossible.satisfied);
    assert_eq!(impossible.satisfying_schedules, 0);
    assert_eq!(impossible.distinct_satisfying_timelines, 0);
    assert_eq!(impossible.max_states_visited, 2);
    assert_eq!(impossible.monitor_states, 4);

    // Also run `tcSingleClient` and merge both test-case reports cleanly!
    let single_cfg = FeedbackPctConfig {
        schedules: 30,
        ..cfg
    };
    let single_out = FeedbackPctEngine::run(
        Arc::clone(&code),
        single_idx,
        Arc::new(ForeignRegistry::new()),
        &single_cfg,
    );
    assert_eq!(single_out.bugs_found, 0);

    let merged = merge_scenario_reports(&[
        single_out.scenario_report.clone(),
        multi_out.scenario_report.clone(),
    ]);
    assert_eq!(
        merged.test_cases,
        vec![
            "tcMultipleClients".to_string(),
            "tcSingleClient".to_string()
        ]
    );
    assert_eq!(merged.total_count, 5);
    assert_eq!(merged.satisfied_count, 4);
}

// ============================================================================
// 5. Cross-Test-Case Merge (`merge_scenario_reports`) & Latest-Per-Test Dedup
// ============================================================================

#[test]
fn merge_scenario_reports_combines_tests_and_deduplicates_reruns_keeping_latest() {
    // Earlier run of tcA (stale — must be superseded by the later run of tcA below!).
    let tc_a_old = ScenarioCoverageReport::new(
        "tcA",
        vec![
            ScenarioEntry {
                name: "Common".to_string(),
                satisfied: true,
                satisfying_schedules: 999,
                distinct_satisfying_timelines: 888,
                max_states_visited: 3,
                monitor_states: 3,
            },
            ScenarioEntry {
                name: "OnlyInA".to_string(),
                satisfied: false,
                satisfying_schedules: 0,
                distinct_satisfying_timelines: 0,
                max_states_visited: 1,
                monitor_states: 3,
            },
        ],
    );

    // Latest run of tcA.
    let tc_a_latest = ScenarioCoverageReport::new(
        "tcA",
        vec![
            ScenarioEntry {
                name: "Common".to_string(),
                satisfied: true,
                satisfying_schedules: 10,
                distinct_satisfying_timelines: 4,
                max_states_visited: 3,
                monitor_states: 3,
            },
            ScenarioEntry {
                name: "OnlyInA".to_string(),
                satisfied: true,
                satisfying_schedules: 2,
                distinct_satisfying_timelines: 2,
                max_states_visited: 3,
                monitor_states: 3,
            },
            ScenarioEntry {
                name: "Never".to_string(),
                satisfied: false,
                satisfying_schedules: 0,
                distinct_satisfying_timelines: 0,
                max_states_visited: 1,
                monitor_states: 4,
            },
        ],
    );

    // Run of tcB.
    let tc_b = ScenarioCoverageReport::new(
        "tcB",
        vec![
            ScenarioEntry {
                name: "Common".to_string(),
                satisfied: true,
                satisfying_schedules: 25,
                distinct_satisfying_timelines: 7,
                max_states_visited: 3,
                monitor_states: 3,
            },
            ScenarioEntry {
                name: "OnlyInA".to_string(),
                satisfied: false,
                satisfying_schedules: 0,
                distinct_satisfying_timelines: 0,
                max_states_visited: 2,
                monitor_states: 3,
            },
            ScenarioEntry {
                name: "Never".to_string(),
                satisfied: false,
                satisfying_schedules: 0,
                distinct_satisfying_timelines: 0,
                max_states_visited: 2,
                monitor_states: 4,
            },
        ],
    );

    let merged = merge_scenario_reports(&[tc_a_old, tc_b, tc_a_latest]);
    assert_eq!(merged.version, SCENARIO_COVERAGE_VERSION);
    assert_eq!(merged.test_cases, vec!["tcA", "tcB"]);
    assert_eq!(merged.total_count, 3);
    assert_eq!(merged.satisfied_count, 2);

    let common = merged
        .scenarios
        .iter()
        .find(|s| s.name == "Common")
        .unwrap();
    assert!(common.satisfied);
    // Must equal 10 + 25 = 35 (NOT 999 + 10 + 25!).
    assert_eq!(common.satisfying_schedules, 35);
    assert_eq!(common.distinct_satisfying_timelines, 11);
    assert_eq!(common.max_states_visited, 3);
    assert_eq!(common.monitor_states, 3);
    assert_eq!(common.covered_by_tests, vec!["tcA", "tcB"]);

    let only_a = merged
        .scenarios
        .iter()
        .find(|s| s.name == "OnlyInA")
        .unwrap();
    assert!(only_a.satisfied);
    assert_eq!(only_a.satisfying_schedules, 2);
    assert_eq!(only_a.distinct_satisfying_timelines, 2);
    assert_eq!(only_a.max_states_visited, 3);
    assert_eq!(only_a.covered_by_tests, vec!["tcA"]);

    let never = merged.scenarios.iter().find(|s| s.name == "Never").unwrap();
    assert!(!never.satisfied);
    assert_eq!(never.satisfying_schedules, 0);
    assert_eq!(never.distinct_satisfying_timelines, 0);
    // Max partial progress across tcA (1) and tcB (2) is 2/4.
    assert_eq!(never.max_states_visited, 2);
    assert_eq!(never.monitor_states, 4);
    assert!(never.covered_by_tests.is_empty());

    let text = render_merged_text(&merged);
    assert!(text.contains("2/3 satisfied across 2 test case(s)"));
    assert!(text.contains("[COVERED]   Common"));
    assert!(text.contains("[UNCOVERED] Never | best partial progress: 2/4 states"));

    let json_str = render_merged_json(&merged);
    let parsed: serde_json::Value = serde_json::from_str(&json_str).expect("valid merged JSON");
    assert_eq!(parsed["version"], 1);
    assert_eq!(parsed["satisfiedCount"], 2);
    assert_eq!(parsed["totalCount"], 3);
    assert!(parsed["scenarios"][0].get("coveredByTests").is_some());
}

#[test]
fn scenario_compliance_observer_implements_feedback_observer_trait() {
    use p_checker::fest::FeedbackObserver;

    let src = r#"
        event eTick;
        machine Main {
            start state S {
                entry {}
            }
        }
        scenario TickSpec observes eTick {
            start hot state Init {
                on eTick goto Done;
            }
            cold state Done {}
        }
    "#;
    let code = compile_src(src);
    let mut obs = ScenarioComplianceObserver::new(code, 0, TimelineRepr::Pairwise);
    obs.on_schedule_start(0);
    obs.on_step(
        0,
        &TransitionMeta {
            actor: MachineInstanceId(1),
            kind: ActionKind::Control,
            sends: Vec::new(),
            created: Vec::new(),
            reads_shared_spec: false,
            ..TransitionMeta::default()
        },
    );
    obs.on_schedule_end(0);

    let report = obs.report();
    assert_eq!(report.scenarios.len(), 1);
    assert_eq!(report.scenarios[0].name, "TickSpec");
    assert!(!report.scenarios[0].satisfied);
    assert_eq!(report.scenarios[0].max_states_visited, 1);
    assert_eq!(report.scenarios[0].monitor_states, 2);
    assert!(obs.report_json().is_ok());
}

#[test]
fn feedback_pct_populates_bug_summary_and_shrunk_trace() {
    // Regression test for P1-3: when FeedbackPctEngine discovers a bug, `to_check_report()`
    // MUST populate `report.bug` (`Some(...)`) AND retain `first_bug_trace`!
    let src = r#"
        event eFail;
        machine Worker {
            start state S {
                on eFail do {
                    assert false, "feedbackpct caught bug";
                }
            }
        }
        machine Main {
            start state Boot {
                entry {
                    var w: Worker;
                    w = new Worker();
                    send w, eFail;
                }
            }
        }
    "#;
    let code = compile_src(src);
    let cfg = FeedbackPctConfig {
        schedules: 10,
        max_steps: 50,
        seed: 7,
        ..FeedbackPctConfig::default()
    };
    let outcome = FeedbackPctEngine::run(code, 0, Arc::new(ForeignRegistry::new()), &cfg);
    assert!(outcome.bugs_found > 0);
    assert!(
        outcome.first_bug_trace.is_some(),
        "expected first failing trace to be retained"
    );
    let report = outcome.to_check_report().expect("to_check_report");
    assert!(!report.ok);
    let bug = report
        .bug
        .as_ref()
        .expect("FeedbackRunOutcome::to_check_report MUST populate report.bug when bugs_found > 0");
    assert!(bug.message.contains("feedbackpct caught bug"));
    assert!(bug.shrunk_steps <= bug.original_steps);
}

// ============================================================================
// DF-3 Formal Soundness Regression Tests (C-12)
// ============================================================================

#[test]
fn c12_start_cold_to_hot_not_falsely_satisfied_even_with_coverage_enabled() {
    // Regression test for C-12 (part A):
    // Scenario starts in `start cold state Init` and immediately transitions to `hot state Running`
    // on `eStart` (never returning to any `cold` state after observing `eStart`).
    // Previously, `ScenarioComplianceObserver::observe_step` replayed historical `cov.states`
    // (which included startup state `Init`), falsely marking the scenario satisfied!
    // Consuming `meta.monitor_transitions` directly MUST keep `satisfied == false`!
    let src = r#"
        event eStart;

        scenario StartColdToHot observes eStart {
            start cold state Init {
                on eStart goto Running;
            }
            hot state Running {}
        }

        machine Main {
            start state Boot {
                entry {
                    announce eStart;
                }
            }
        }
    "#;

    let code = compile_src(src);

    // 1. Direct `ScenarioComplianceObserver` with `CoverageTracker` enabled on `Runtime`:
    let code_attached = p_checker::fest::scenarios::ensure_scenarios_attached(Arc::clone(&code), 0);
    let mut rt = p_vm::runtime::Runtime::new_with_observers(
        Arc::clone(&code_attached),
        0,
        Arc::new(ForeignRegistry::new()),
        p_vm::runtime::RuntimeConfig::default(),
        None,
        Some(p_vm::replay::CoverageTracker::new()),
    )
    .expect("runtime init");
    let mut obs =
        ScenarioComplianceObserver::new(Arc::clone(&code_attached), 0, TimelineRepr::Hybrid);
    obs.observe_runtime_initial(&rt);

    let mut step = 0usize;
    loop {
        let enabled = p_vm::VmStepper::enabled_actions(&rt);
        if enabled.is_empty() {
            break;
        }
        let meta = p_vm::VmStepper::step(&mut rt, enabled[0]).expect("step");
        obs.observe_step(step, &meta, &rt);
        step += 1;
    }
    let fb = obs.finish_schedule(0);
    assert_eq!(
        fb.satisfied_in_schedule, 0,
        "C-12: start cold -> hot transition must NEVER be falsely marked satisfied"
    );
    let report = obs.report();
    assert_eq!(report.scenarios.len(), 1);
    assert!(
        !report.scenarios[0].satisfied,
        "C-12: StartColdToHot must remain unsatisfied (report={report:?})"
    );
    assert_eq!(report.scenarios[0].satisfying_schedules, 0);

    // 2. End-to-end `FeedbackPctEngine`:
    let outcome = FeedbackPctEngine::run(
        code,
        0,
        Arc::new(ForeignRegistry::new()),
        &FeedbackPctConfig {
            schedules: 5,
            max_steps: 20,
            ..FeedbackPctConfig::default()
        },
    );
    assert_eq!(outcome.bugs_found, 0);
    assert_eq!(outcome.scenario_report.scenarios.len(), 1);
    assert!(
        !outcome.scenario_report.scenarios[0].satisfied,
        "C-12: FeedbackPctEngine must NOT falsely mark StartColdToHot satisfied"
    );
}

#[test]
fn c12_assume_false_pruned_schedule_does_not_satisfy_scenario_or_pollute_corpus() {
    // Regression test for C-12 (part B):
    // Step 1 transitions the scenario into `cold state Done`; Step 2 executes `assume false;`.
    // Because the schedule is pruned by `assume false`, `FeedbackPctEngine` MUST NOT record the
    // scenario as satisfied, MUST NOT record `max_states_visited` from the aborted schedule, and
    // MUST NOT insert the pruned timeline into the novelty corpus!
    let src = r#"
        event eHit;
        event eStep1;
        event eStep2;

        scenario ReachColdThenPrune observes eHit {
            start hot state Wait {
                on eHit goto Done;
            }
            cold state Done {}
        }

        machine Main {
            start state Boot {
                entry {
                    send this, eStep1;
                }
                on eStep1 do {
                    announce eHit;
                    send this, eStep2;
                }
                on eStep2 do {
                    assume false;
                }
            }
        }
    "#;

    let code = compile_src(src);
    let outcome = FeedbackPctEngine::run(
        code,
        0,
        Arc::new(ForeignRegistry::new()),
        &FeedbackPctConfig {
            schedules: 8,
            max_steps: 20,
            ..FeedbackPctConfig::default()
        },
    );
    assert_eq!(outcome.bugs_found, 0);
    assert_eq!(
        outcome.schedules_explored, 8,
        "all 8 schedules should be run and pruned cleanly by `assume false`"
    );
    assert_eq!(
        outcome.distinct_timelines, 0,
        "C-12: pruned schedules must NOT be inserted into novelty corpus"
    );
    assert_eq!(outcome.scenario_report.scenarios.len(), 1);
    assert!(
        !outcome.scenario_report.scenarios[0].satisfied,
        "C-12: `assume false` pruned schedule must NOT satisfy scenario"
    );
    assert_eq!(outcome.scenario_report.scenarios[0].satisfying_schedules, 0);
    assert_eq!(
        outcome.scenario_report.scenarios[0].max_states_visited, 0,
        "C-12: aborted schedule must NOT leave partial state progress"
    );
}
