"""OpenAI-compatible client for pine (Python build): /models + streaming chat with tool calls."""
import json
import urllib.error
import urllib.request


class ApiError(Exception):
    pass


def _headers(cfg, json_body=False):
    h = {"Accept": "application/json"}
    if json_body:
        h["Content-Type"] = "application/json"
    if cfg.get("api_key"):
        h["Authorization"] = "Bearer " + cfg["api_key"]
    return h


def _url(cfg, path):
    return cfg["base_url"].rstrip("/") + "/" + path.lstrip("/")


def list_models(cfg):
    req = urllib.request.Request(_url(cfg, "models"), headers=_headers(cfg))
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            data = json.load(r)
    except urllib.error.HTTPError as e:
        body = e.read().decode("utf-8", "replace")[:300]
        raise ApiError("HTTP %s: %s" % (e.code, body))
    except Exception as e:
        raise ApiError(str(e))
    out = []
    for m in data.get("data", []):
        if isinstance(m, str):
            out.append((m, ""))
        else:
            mid = m.get("id", "")
            if mid:
                out.append((mid, m.get("owned_by", "") or m.get("provider", "")))
    return out


def chat_stream(cfg, messages, tools, on_delta=None, model=None):
    """Stream a chat completion. Returns {content, tool_calls, usage}."""
    body = {
        "model": model or cfg["model"],
        "messages": messages,
        "stream": True,
        "stream_options": {"include_usage": True},
    }
    if tools:
        body["tools"] = tools
        body["tool_choice"] = "auto"
    req = urllib.request.Request(
        _url(cfg, "chat/completions"),
        data=json.dumps(body).encode("utf-8"),
        headers=_headers(cfg, json_body=True),
    )

    content = ""
    tool_calls = []
    usage = None
    try:
        resp = urllib.request.urlopen(req, timeout=300)
    except urllib.error.HTTPError as e:
        raw = e.read().decode("utf-8", "replace")
        try:
            msg = json.loads(raw)["error"]["message"]
        except Exception:
            msg = raw[:400]
        raise ApiError("API error HTTP %s: %s" % (e.code, msg))
    except Exception as e:
        raise ApiError("request failed: %s" % e)

    with resp:
        for raw in resp:
            line = raw.decode("utf-8", "replace").strip()
            if not line.startswith("data:"):
                continue
            payload = line[5:].strip()
            if not payload or payload == "[DONE]":
                continue
            try:
                j = json.loads(payload)
            except Exception:
                continue
            if j.get("usage"):
                usage = j["usage"]
            choices = j.get("choices") or []
            delta = (choices[0].get("delta") if choices else None) or {}
            if delta.get("content"):
                content += delta["content"]
                if on_delta:
                    on_delta(delta["content"])
            for tc in delta.get("tool_calls") or []:
                idx = tc.get("index", 0)
                while len(tool_calls) <= idx:
                    tool_calls.append({"id": "", "name": "", "arguments": ""})
                slot = tool_calls[idx]
                if tc.get("id"):
                    slot["id"] = tc["id"]
                fn = tc.get("function") or {}
                if fn.get("name"):
                    slot["name"] += fn["name"]
                if fn.get("arguments"):
                    slot["arguments"] += fn["arguments"]
    return {"content": content, "tool_calls": tool_calls, "usage": usage}
