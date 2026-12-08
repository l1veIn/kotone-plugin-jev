//! 真实 TypeSafe AI Jev System-1 接口冒烟测试（默认 ignore，通过环境变量 JEV_TEST_API_KEY 运行）。

use serde_json::json;

use kotone_plugin_jev::client::{
    ChoiceOption, ChooseRequest, JevEngine, ScoreRequest, YesNoRequest,
};
use kotone_plugin_jev::state::JevConfig;

#[tokio::test]
#[ignore = "requires live JEV_TEST_API_KEY and network access"]
async fn live_typesafe_jev_systemone_smoke() {
    let key = std::env::var("JEV_TEST_API_KEY")
        .expect("JEV_TEST_API_KEY must be set in environment for live smoke test");
    assert!(!key.trim().is_empty(), "JEV_TEST_API_KEY must not be blank");

    let cfg = JevConfig {
        api_key: Some(key),
        ..JevConfig::default()
    };
    let engine = JevEngine::new(cfg);

    let choose_res = engine
        .choose(ChooseRequest {
            context: json!({
                "game": "league-of-legends",
                "inTeamfight": true,
                "hpPercent": 18,
                "lastUserMessageSecAgo": 45
            }),
            options: vec![
                ChoiceOption {
                    id: "stay_silent".into(),
                    description: Some("玩家正在激烈团战，保持安静不打扰".into()),
                },
                ChoiceOption {
                    id: "react_game".into(),
                    description: Some("立刻开口聊游戏局势".into()),
                },
                ChoiceOption {
                    id: "casual_checkin".into(),
                    description: Some("打招呼闲聊日常".into()),
                },
            ],
            instructions: Some(
                "判断桌面伙伴此刻是否适合主动开口；团战专注时务必选择 stay_silent。".into(),
            ),
            persona: None,
            preference_note: Some("团战和紧张操作时别打扰".into()),
            tag: Some("live_smoke_choose".into()),
        })
        .await
        .expect("live jev.choose failed");
    assert!(!choose_res.choice.is_empty());
    assert!((0.0..=1.0).contains(&choose_res.probability));
    println!(
        "[LIVE SMOKE] jev.choose -> choice={}, probability={:.4}, confidence={:.4}, latency={}ms, scores={:?}",
        choose_res.choice,
        choose_res.probability,
        choose_res.confidence,
        choose_res.latency_ms,
        choose_res.scores
    );

    let yn_res = engine
        .yes_no(YesNoRequest {
            context: json!("Player just finished a long match, exited the game client to desktop, and has been resting quietly for 2 minutes."),
            question: "Is this a reasonable low-interruption moment for a gentle check-in?".into(),
            threshold: 0.5,
            true_label: Some("Game ended and player is relaxed on desktop".into()),
            false_label: Some("Player is busy or in an intense task".into()),
            tag: Some("live_smoke_yes_no".into()),
        })
        .await
        .expect("live jev.yes_no failed");
    assert!((0.0..=1.0).contains(&yn_res.probability));
    println!(
        "[LIVE SMOKE] jev.yes_no -> yes={}, probability={:.4}, threshold={:.2}, latency={}ms",
        yn_res.yes, yn_res.probability, yn_res.threshold, yn_res.latency_ms
    );

    let score_res = engine
        .score(ScoreRequest {
            context: json!({
                "game": "counter-strike-2",
                "round": "12-11 match point",
                "alive": true,
                "clutch1v2": true
            }),
            question: "How intense and high-focus is the player's current moment?".into(),
            levels: vec![
                "Idle / menu browsing".into(),
                "Casual warmup".into(),
                "Active normal round".into(),
                "High-stakes clutch / match point".into(),
            ],
            tag: Some("live_smoke_score".into()),
        })
        .await
        .expect("live jev.score failed");
    assert!((0.0..=1.0).contains(&score_res.probability));
    println!(
        "[LIVE SMOKE] jev.score -> score={:.4}, probability={:.4}, confidence={:.4}, latency={}ms, probs={:?}",
        score_res.score,
        score_res.probability,
        score_res.confidence,
        score_res.latency_ms,
        score_res.probabilities
    );
}
