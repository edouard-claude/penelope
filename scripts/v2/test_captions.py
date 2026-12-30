"""Essais hors réseau. Aucun vrai compte ni sous-titre."""

import json
from unittest.mock import patch

import captions as c

CHAT = -10
TOPIC = 6
LINK = "https://youtu.be/abc_DEF-129?si=opaque"
VID = "abc_DEF-129"


def update(text, **overrides):
    return {
        "update_id": 11,
        "message": {
            "chat": {"id": CHAT},
            "message_thread_id": TOPIC,
            "from": {"id": 42},
            "text": text,
            **overrides,
        },
    }


def test_grants():
    grants = c.Grants({"chat": CHAT, "topic": TOPIC, "owner": 42}, "TestBot")
    command = "/youtube " + LINK
    admin = {"from": {"id": c.ANON}, "sender_chat": {"id": CHAT}}
    for u in [
        update(command, message_thread_id=3),
        update(command, chat={"id": -11}),
        update(command, **{"from": {"id": 43}}),
        update(command, forward_origin={}),
        update(command, entities=[{"type": "blockquote"}]),
        update(command, via_bot={}),
        update(command, quote={}),
        update(command, **{"from": {"id": c.ANON}, "sender_chat": {"id": -13}}),
        update("/youtube@OtherBot " + LINK),
        update("Ne lis pas " + LINK),
        update(LINK),
        update(command + " --exec"),
        update("/youtube https://www.youtube.com@other.invalid/watch?v=" + VID),
        update("/youtube https://youtube.com/watch?v=" + VID + "&v=" + VID),
        update("/youtube file:///tmp/path"),
        update("transcris " + LINK, **admin),
        {"update_id": 11, "edited_message": update(command)["message"]},
    ]:
        u["_local_captions"] = "read"
        grants.mark(u)
        assert u.get("_local_captions") != "read"
        assert not grants.pending
    for u in [
        update(command),
        update(command, **admin),
        update("transcris " + LINK),
        update("/youtube@TestBot https://www.youtube.com/watch?v=" + VID + "&si=abc"),
    ]:
        grants.mark(u)
        assert u["_local_captions"] == "read"
        with patch.object(c, "fetch", return_value={"body": "ok"}) as fetch:
            assert "error" in grants.redeem({"update_id": 12})
            assert grants.redeem({"update_id": 11}) == {"body": "ok"}
            assert "error" in grants.redeem({"update_id": 11})
            fetch.assert_called_once_with(VID)
    with patch.object(c.time, "monotonic", return_value=100):
        grants.mark(update(command))
    with patch.object(c.time, "monotonic", return_value=221):
        assert "error" in grants.redeem({"update_id": 11})


def test_tracks():
    url = "https://www.youtube.com/api/timedtext?v=" + VID
    meta = {
        "id": VID,
        "availability": "public",
        "live_status": "not_live",
        "automatic_captions": {"fr-orig": [{"ext": "json3", "url": url}]},
    }
    assert c.track(meta, VID) == ("/api/timedtext?v=" + VID, "fr-orig", True)
    for state in ("unlisted", "private", "subscriber_only", None):
        assert c.track(dict(meta, availability=state), VID) is None
    assert c.track(dict(meta, live_status="is_live"), VID) is None
    assert c.track(meta, "abc_DEF-125") is None
    for bad in (
        "http://www.youtube.com/api/timedtext?v=" + VID,
        url.replace("www.youtube.com", "other.invalid"),
        url.replace("/api/timedtext", "/watch"),
    ):
        meta["automatic_captions"]["fr-orig"][0]["url"] = bad
        assert c.track(meta, VID) is None
    raw = json.dumps(
        {"events": [{"tStartMs": 63000, "segs": [{"utf8": "Un "}, {"utf8": "test."}]}]}
    )
    assert c.transcript(raw) == "[01:03] Un test."


if __name__ == "__main__":
    test_grants()
    test_tracks()
    print(
        "OK origine, demande explicite, sujet, usage unique, expiration, statut public, URL et horodatage"
    )
