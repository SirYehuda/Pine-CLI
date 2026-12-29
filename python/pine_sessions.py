"""Saved conversations for the Python build — same ~/.pine/sessions/*.json layout."""
import json
import os
import time

import pine_config


def _dir():
    return pine_config.sessions_dir()


def new_id():
    return "s%x" % int(time.time() * 1000)


def list_all():
    out = []
    try:
        for fn in os.listdir(_dir()):
            if not fn.endswith(".json"):
                continue
            try:
                with open(os.path.join(_dir(), fn), "r", encoding="utf-8") as f:
                    s = json.load(f)
                if isinstance(s, dict):
                    out.append(s)
            except Exception:
                continue
    except FileNotFoundError:
        pass
    out.sort(key=lambda s: s.get("updatedAt", 0), reverse=True)
    return out


def save(session):
    try:
        os.makedirs(_dir(), exist_ok=True)
        with open(os.path.join(_dir(), str(session.get("id", "x")) + ".json"), "w", encoding="utf-8") as f:
            json.dump(session, f, indent=2)
    except Exception:
        pass


def load(sid):
    try:
        with open(os.path.join(_dir(), sid + ".json"), "r", encoding="utf-8") as f:
            return json.load(f)
    except Exception:
        return None


def title_of(messages):
    for m in messages:
        if m.get("role") == "user" and isinstance(m.get("content"), str):
            t = " ".join(m["content"].split())
            return t[:47] + "…" if len(t) > 48 else t
    return "New session"
