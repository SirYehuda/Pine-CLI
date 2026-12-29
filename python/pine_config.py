"""Config for pine (Python build) — same ~/.pine/config.json as the JS and Rust builds."""
import json
import os


def pine_dir():
    return os.path.join(os.path.expanduser("~"), ".pine")


def config_path():
    return os.path.join(pine_dir(), "config.json")


def _read_file():
    try:
        with open(config_path(), "r", encoding="utf-8") as f:
            return json.load(f)
    except Exception:
        return {}


def load():
    f = _read_file()
    cfg = {
        "api_key": f.get("apiKey", ""),
        "base_url": f.get("baseUrl", ""),
        "model": f.get("model", ""),
        "theme": f.get("theme", "matrix"),
        "permissions": f.get("permissions") or {},
        "pinned": f.get("pinnedModels") or [],
        "recent": f.get("recentModels") or [],
        "fallbacks": f.get("fallbackModels") or [],
        "format_command": f.get("formatCommand", ""),
    }
    # PINE_* env overrides; saved config wins over the ambient OPENAI_* variables
    if os.environ.get("PINE_API_KEY"):
        cfg["api_key"] = os.environ["PINE_API_KEY"]
    elif not cfg["api_key"] and os.environ.get("OPENAI_API_KEY"):
        cfg["api_key"] = os.environ["OPENAI_API_KEY"]
    if os.environ.get("PINE_BASE_URL"):
        cfg["base_url"] = os.environ["PINE_BASE_URL"]
    elif not cfg["base_url"]:
        cfg["base_url"] = os.environ.get("OPENAI_BASE_URL") or os.environ.get("OPENAI_API_BASE") or ""
    if os.environ.get("PINE_MODEL"):
        cfg["model"] = os.environ["PINE_MODEL"]
    if not cfg["base_url"]:
        cfg["base_url"] = "https://api.openai.com/v1"
    if not cfg["model"]:
        cfg["model"] = "gpt-4o-mini"
    return cfg


def save(cfg):
    f = _read_file()
    f.update({
        "apiKey": cfg.get("api_key", ""),
        "baseUrl": cfg.get("base_url", ""),
        "model": cfg.get("model", ""),
        "theme": cfg.get("theme", "matrix"),
        "permissions": cfg.get("permissions", {}),
        "pinnedModels": cfg.get("pinned", []),
        "recentModels": cfg.get("recent", []),
        "fallbackModels": cfg.get("fallbacks", []),
        "formatCommand": cfg.get("format_command", ""),
    })
    try:
        os.makedirs(pine_dir(), exist_ok=True)
        with open(config_path(), "w", encoding="utf-8") as fh:
            json.dump(f, fh, indent=2)
    except Exception:
        pass


def perm(cfg, category):
    p = cfg.get("permissions") or {}
    return p.get(category, "ask")


def set_perm(cfg, category, value):
    p = dict(cfg.get("permissions") or {})
    p[category] = value
    cfg["permissions"] = p
    save(cfg)


def sessions_dir():
    return os.path.join(pine_dir(), "sessions")


def backups_dir():
    return os.path.join(pine_dir(), "backups", "last")
