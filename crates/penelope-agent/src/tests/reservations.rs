use super::*;
use penelope_kernel::budget::UsageRecord;
use std::time::Duration;

async fn parent(s: &AgentServices, limit: f64) -> TurnSpec {
    let sid = session(s).await;
    // Fixture du contrat public, indépendante du moteur de mission.
    let generation = "essai";
    let raw = json!({"generation":generation,"state":"running","budget_usd":limit,
        "deadline_ms":s.clock.now_ms()+60_000});
    let key = format!("mission.{sid}");
    let identity = serde_json::to_vec(&(&sid, generation)).unwrap();
    let run = format!("m_{}", penelope_kernel::canonical::sha256_hex(&identity));
    s.store
        .write(move |tx| penelope_store::kv_set(tx, &key, &raw.to_string()))
        .await
        .unwrap();
    let mut info = penelope_llm::catalog::ModelInfo::minimal("mock/model", "mock", 4096);
    info.max_output = Some(1);
    info.price_completion = 0.25;
    s.catalog.upsert(vec![info]);
    TurnSpec {
        run_id: Some(run.into()),
        ..request(&sid)
    }
}

async fn held(s: &AgentServices) -> f64 {
    s.store
        .read(|c| {
            Ok(c.query_row(
                "SELECT coalesce(sum(held_usd),0) FROM call_reservations",
                [],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn three_children_cannot_spend_the_same_balance() {
    let (_dir, s, p) = setup().await;
    let child = parent(&s, 0.50).await;
    p.slow(Duration::from_millis(500))
        .set_usage(Usage {
            cost_usd: Some(0.125),
            ..Default::default()
        })
        .reply("a")
        .reply("b");
    let agent = AgentLoop::new(s.clone(), p.clone()).delegated();
    let e = exec(false);
    let (a, b, c) = tokio::join!(
        agent.run_memory(child.clone(), &e),
        agent.run_memory(child.clone(), &e),
        agent.run_memory(child.clone(), &e)
    );
    let results = [a.unwrap(), b.unwrap(), c.unwrap()];
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, TurnOutcome::Answered { .. }))
            .count(),
        2,
        "{results:?}"
    );
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r,TurnOutcome::Failed{error} if error.contains("budget")))
            .count(),
        1
    );
    assert_eq!(p.call_count(), 2);
    assert_eq!(held(&s).await, 0.0);
    assert_eq!(
        s.budget.spent_run(child.run().unwrap()).await.unwrap(),
        0.25
    );
    p.slow(Duration::ZERO)
        .reply("troisième après rapprochement");
    assert!(matches!(
        agent.run_memory(child.clone(), &e).await.unwrap(),
        TurnOutcome::Answered { .. }
    ));
    assert_eq!(
        s.budget
            .spent_session(child.session_id.as_str())
            .await
            .unwrap(),
        0.375
    );
}

#[tokio::test]
async fn reservations_survive_interruption_and_unknown_cost() {
    let (_dir, s, p) = setup().await;
    let child = parent(&s, 0.50).await;
    let agent = AgentLoop::new(s.clone(), p.clone()).delegated();
    let e = exec(false);
    p.slow(Duration::from_secs(30));
    {
        let call = agent.run_memory(child.clone(), &e);
        tokio::select! {
            result=call=>panic!("réponse anticipée {result:?}"),
            _=tokio::time::timeout(Duration::from_secs(3),async {
                while p.call_count()==0 {tokio::time::sleep(Duration::from_millis(5)).await}
            })=>assert_eq!(p.call_count(),1)
        }
    }
    assert_eq!(s.llm_state.recover_on_boot().await.unwrap().len(), 1);
    assert_eq!(held(&s).await, 0.25);
    p.slow(Duration::ZERO)
        .set_usage(Usage::default())
        .reply("sans prix");
    agent.run_memory(child.clone(), &e).await.unwrap();
    assert_eq!(held(&s).await, 0.50);
    let id: String = s
        .store
        .read(|c| {
            Ok(c.query_row(
                "SELECT request_id FROM call_reservations WHERE usage_id IS NOT NULL",
                [],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap();
    let bill = UsageRecord {
        session_id: Some(child.session_id.to_string()),
        run_id: child.run().map(str::to_owned),
        cost_usd: 0.125,
        ..Default::default()
    };
    s.budget
        .record_call(bill.clone(), Some(id.clone()))
        .await
        .unwrap();
    assert!(s.budget.record_call(bill, Some(id)).await.is_err());
    assert_eq!(held(&s).await, 0.25);
    assert_eq!(
        s.budget
            .spent_session(child.session_id.as_str())
            .await
            .unwrap(),
        0.125
    );
    agent.run_memory(child, &e).await.unwrap();
    assert_eq!(p.call_count(), 2);
}

#[tokio::test]
async fn reservations_distinguish_before_send_from_ambiguous_cancellation() {
    let (_dir, s, p) = setup().await;
    let child = parent(&s, 0.25).await;
    let agent = AgentLoop::new(s.clone(), p.clone()).delegated();
    let e = exec(false);
    let mut cancelled = child.clone();
    cancelled.cancel = CancelToken::new();
    cancelled.cancel.cancel();
    agent.run_memory(cancelled, &e).await.unwrap();
    assert_eq!(p.call_count(), 0);
    p.push(Scripted::Error(LlmErrorKind::BadRequest, "refus".into()));
    agent.run_memory(child.clone(), &e).await.unwrap();
    assert_eq!(held(&s).await, 0.0);
    p.push(Scripted::Error(
        LlmErrorKind::Cancelled,
        "interruption".into(),
    ));
    agent.run_memory(child.clone(), &e).await.unwrap();
    assert_eq!(held(&s).await, 0.25);
    agent.run_memory(child, &e).await.unwrap();
    assert_eq!(p.call_count(), 2);
}

#[tokio::test]
async fn unknown_tariffs_keep_a_share_for_each_child_and_never_resume_a_held_parent() {
    let (_dir, s, p) = setup().await;
    let mut child = parent(&s, 0.50).await;
    child.model_id = "sans-tarif".into();
    let agent = AgentLoop::new(s.clone(), p.clone()).delegated();
    let e = exec(false);
    p.set_usage(Usage::default()).reply("un").reply("deux");
    for _ in 0..2 {
        assert!(matches!(
            agent.run_memory(child.clone(), &e).await.unwrap(),
            TurnOutcome::Answered { .. }
        ));
    }
    let share = s.config.config().budget.turn_checkpoint_usd / f64::from(TURN_CALLS);
    assert!(share > 0.0);
    assert_eq!(held(&s).await, 2.0 * share);
    let key = format!("mission.{}", child.session_id);
    s.store.write(move |tx|{
        tx.execute("UPDATE kv SET v=json_set(v,'$.state','waiting','$.hold',json_object('by','owner')) WHERE k=?",[key])?;
        Ok(())
    }).await.unwrap();
    let outcome = penelope_llm::admission::INTERACTIVE
        .scope(true, agent.run_memory(child, &e))
        .await
        .unwrap();
    assert!(matches!(outcome, TurnOutcome::Cancelled));
    assert_eq!(p.call_count(), 2);
}
