"""Tools for pine (Python build) — same six as the JS and Rust builds."""
import os
import re
import subprocess

import pine_config

SKIP_DIRS = {".git", "node_modules", "target", "dist", "build", ".pine"}


def _def(name, desc, props, required):
    return {
        "type": "function",
        "function": {
            "name": name,
            "description": desc,
            "parameters": {"type": "object", "properties": props, "required": required},
        },
    }


def definitions():
    return [
        _def("list_files", "List files in the project directory tree.",
             {"path": {"type": "string"}, "depth": {"type": "integer"}}, []),
        _def("read_file", "Read a text file with line numbers.",
             {"path": {"type": "string"}, "offset": {"type": "integer"}, "limit": {"type": "integer"}}, ["path"]),
        _def("write_file", "Create or overwrite a file with the given content.",
             {"path": {"type": "string"}, "content": {"type": "string"}}, ["path", "content"]),
        _def("edit_file", "Replace an exact text block in a file.",
             {"path": {"type": "string"}, "old_text": {"type": "string"}, "new_text": {"type": "string"}},
             ["path", "old_text", "new_text"]),
        _def("search_files", "Search file contents for a text or regex pattern.",
             {"pattern": {"type": "string"}, "path": {"type": "string"}}, ["pattern"]),
        _def("run_command", "Run a shell command in the project directory and return its output.",
             {"command": {"type": "string"}}, ["command"]),
    ]


def _category(name):
    if name == "run_command":
        return "bash"
    if name in ("write_file", "edit_file"):
        return "edit"
    return ""


def _resolve(root, path):
    return os.path.normpath(os.path.join(root, path or "."))


def _inside(root, path):
    root = os.path.normpath(root)
    return path == root or path.startswith(root + os.sep)


def _backup(root, path):
    if not os.path.exists(path):
        return
    rel = os.path.relpath(path, root)
    dest = os.path.join(pine_config.backups_dir(), rel)
    try:
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        with open(path, "rb") as src, open(dest, "wb") as dst:
            dst.write(src.read())
    except Exception:
        pass


def _walk(dirname, level, depth, prefix, out):
    try:
        entries = sorted(os.listdir(dirname))
    except OSError:
        return
    for name in entries[:80]:
        if name in SKIP_DIRS:
            continue
        full = os.path.join(dirname, name)
        out.append(prefix + name + ("/" if os.path.isdir(full) else ""))
        if os.path.isdir(full) and level < depth:
            _walk(full, level + 1, depth, prefix + "  ", out)


def run(name, args, root, read_only, auto_approve, cfg, ask):
    """Execute a tool. ask(question) -> bool for mutating tools."""
    if read_only and name in ("write_file", "edit_file", "run_command"):
        return "Error: %s is disabled in this mode (read-only)." % name

    cat = _category(name)
    if cat and pine_config.perm(cfg, cat) == "deny":
        return "%s denied: permission for \"%s\" is set to deny." % (name, cat)

    def allowed(question):
        if auto_approve or (cat and pine_config.perm(cfg, cat) == "allow"):
            return True
        return ask(question)

    path_arg = args.get("path") or ""

    if name == "list_files":
        target = _resolve(root, path_arg)
        if not _inside(root, target):
            return "Error: path is outside the project directory"
        depth = max(1, min(4, int(args.get("depth") or 2)))
        out = []
        _walk(target, 1, depth, "", out)
        return "\n".join(out) if out else "(empty)"

    if name == "read_file":
        target = _resolve(root, path_arg)
        if not _inside(root, target):
            return "Error: path is outside the project directory"
        try:
            with open(target, "r", encoding="utf-8", errors="replace") as f:
                lines = f.read().split("\n")
        except Exception as e:
            return "Error: %s" % e
        start = max(1, int(args.get("offset") or 1))
        limit = max(1, min(2000, int(args.get("limit") or 250)))
        return "\n".join("%d: %s" % (start + i, l) for i, l in enumerate(lines[start - 1:start - 1 + limit]))

    if name == "write_file":
        target = _resolve(root, path_arg)
        if not _inside(root, target):
            return "Error: path is outside the project directory"
        content = args.get("content", "")
        if not allowed("Write %s (%d chars)?" % (os.path.relpath(target, root), len(content))):
            return "Skipped by user"
        _backup(root, target)
        try:
            os.makedirs(os.path.dirname(target) or ".", exist_ok=True)
            with open(target, "w", encoding="utf-8") as f:
                f.write(content)
            return "Wrote %d chars to %s" % (len(content), os.path.relpath(target, root))
        except Exception as e:
            return "Error: %s" % e

    if name == "edit_file":
        target = _resolve(root, path_arg)
        if not _inside(root, target):
            return "Error: path is outside the project directory"
        try:
            with open(target, "r", encoding="utf-8") as f:
                text = f.read()
        except Exception as e:
            return "Error: %s" % e
        old = args.get("old_text", "")
        new = args.get("new_text", "")
        if old not in text:
            return "Error: old_text not found in file"
        if not allowed("Edit %s?" % os.path.relpath(target, root)):
            return "Skipped by user"
        _backup(root, target)
        try:
            with open(target, "w", encoding="utf-8") as f:
                f.write(text.replace(old, new, 1))
            return "Edited %s" % os.path.relpath(target, root)
        except Exception as e:
            return "Error: %s" % e

    if name == "search_files":
        pattern = args.get("pattern", "")
        target = _resolve(root, path_arg)
        if not _inside(root, target):
            return "Error: path is outside the project directory"
        try:
            rx = re.compile(pattern)
        except re.error:
            rx = None
        hits = []
        for base, dirs, files in os.walk(target):
            dirs[:] = [d for d in dirs if d not in SKIP_DIRS]
            for fn in files:
                p = os.path.join(base, fn)
                try:
                    with open(p, "r", encoding="utf-8", errors="ignore") as f:
                        for i, line in enumerate(f, 1):
                            if (rx.search(line) if rx else pattern in line):
                                hits.append("%s:%d: %s" % (os.path.relpath(p, root), i, line.strip()))
                                if len(hits) > 200:
                                    return "\n".join(hits)
                except Exception:
                    continue
        return "\n".join(hits) if hits else "(no matches)"

    if name == "run_command":
        cmd = args.get("command", "")
        if not allowed("Run: %s" % cmd):
            return "Skipped by user"
        try:
            p = subprocess.run(["sh", "-c", cmd], cwd=root, capture_output=True, text=True, timeout=120)
        except Exception as e:
            return "Error: %s" % e
        out = p.stdout or ""
        if p.stderr:
            out += "\n[stderr]\n" + p.stderr
        return out if out.strip() else "(exit %d)" % p.returncode

    return "Error: unknown tool %s" % name
