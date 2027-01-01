use super::*;
#[tokio::test]
async fn speech_interrupts_an_unfinished_turn_before_the_next_pause() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("s");
    let server = tokio::net::UnixListener::bind(&socket).unwrap();
    let provider = Arc::new(penelope_llm::mock::MockProvider::new());
    provider.set_transcript(Some("Bonjour"));
    let audio = Audio {
        stt: ("asr".into(), provider.clone()),
        tts: Some(("tts".into(), provider.clone())),
        language: "fr".into(),
        prefs: Default::default(),
        socket,
        session: "test".into(),
        _lease: tempfile::tempfile().unwrap(),
    };
    let (mut mic, pcm) = tokio::io::duplex(FRAME * 2);
    let (sink, mut speaker) = tokio::io::duplex(65536);
    let listener = transport::serve(&audio, 650, pcm, sink, false, false);
    let input = async {
        mic.write_all(&[8; FRAME * 5]).await.unwrap();
        mic.write_all(&[0; FRAME * 25]).await.unwrap();
        let mut info = BufReader::new(server.accept().await.unwrap().0);
        info.read_line(&mut String::new()).await.unwrap();
        info.get_mut().write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"session\":\"test\",\"local\":true,\"quiet\":false}}\n").await.unwrap();
        let mut chat = BufReader::new(server.accept().await.unwrap().0);
        let mut line = String::new();
        chat.read_line(&mut line).await.unwrap();
        assert!(line.contains("Bonjour"));
        chat.get_mut().write_all(b"{\"params\":{\"type\":\"reasoning\",\"text\":\"secret.\"}}\n{\"params\":{\"type\":\"delta\",\"text\":\"Bien entendu. Voici \"}}\n").await.unwrap();
        for expected in b"RSTW" {
            let n = speaker.read_u32().await.unwrap();
            let mut body = vec![0; n as usize];
            speaker.read_exact(&mut body).await.unwrap();
            assert_eq!(body[0], *expected);
        }
        assert_eq!(provider.spoken.lock().unwrap()[0].0, "Bien entendu.");
        mic.write_all(&[8; FRAME * 4]).await.unwrap();
        assert_eq!(speaker.read_u32().await.unwrap(), 1);
        assert_eq!(speaker.read_u8().await.unwrap(), b'S');
        assert_eq!(
            chat.read_u8().await.unwrap_err().kind(),
            std::io::ErrorKind::UnexpectedEof
        );
    };
    timeout(Duration::from_secs(3), async {
        tokio::select! { r=listener=>panic!("écoute terminée {r:?}"),_=input=>{} }
    })
    .await
    .unwrap();
}

#[test]
fn hesitation_and_stop_are_not_mission_orders() {
    for prefix in [
        "Attends...",
        "je réfléchis",
        "Et concernant",
        "Peux-tu regarder les",
        "euh",
        "Non, finalement...",
    ] {
        assert!(incomplete(prefix));
    }
    assert!(!incomplete("Non, finalement pour Bangkok."));
    assert_eq!(normalized("Tais-toi !"), "tais toi");
    assert_ne!(normalized("Arrête la mission"), "tais toi");
}
#[test]
fn native_packets_keep_their_boundaries() {
    let mut out = Vec::new();
    packet(&mut out, b'W', &[0, 1, 2]).unwrap();
    packet(&mut out, b'S', &[]).unwrap();
    assert_eq!(out, b"\x00\x00\x00\x04W\x00\x01\x02\x00\x00\x00\x01S");
}

#[test]
fn silence_and_saturation_keep_memory_bounded() {
    let mut vad = Detector::new(650);
    vad.configure(700, 200);
    for _ in 0..180000 {
        assert_eq!(vad.push(&[0; FRAME]), Signal::Silence);
        assert!(vad.snapshot().is_none());
    }
    for _ in 0..10 {
        vad.push(&[8; FRAME]);
    }
    assert_eq!(vad.snapshot().unwrap().len(), 18 * FRAME);
    for _ in 0..32 {
        assert_eq!(vad.push(&[0; FRAME]), Signal::Silence)
    }
    for _ in 0..5 {
        assert_eq!(vad.push(&[8; FRAME]), Signal::Silence)
    }
    for _ in 0..34 {
        vad.push(&[0; FRAME]);
    }
    assert!(matches!(vad.push(&[0; FRAME]), Signal::End(_)));
}

#[test]
fn policy_is_per_thread_and_respects_quiet_and_explicit_text() {
    use penelope_kernel::config::{Voice, VoiceResponse};
    let mut prefs = Voice::default();
    prefs.conversations.insert("b".into(), VoiceResponse::Text);
    assert!(prefs.aloud("a", true, false, "Bonjour"));
    assert!(!prefs.aloud("b", true, false, "Bonjour"));
    assert!(!prefs.aloud("a", true, true, "Bonjour"));
    assert!(!prefs.aloud("a", true, false, "Réponds-moi par écrit"));
    assert!(!prefs.aloud("a", false, false, "Bonjour"));
}
