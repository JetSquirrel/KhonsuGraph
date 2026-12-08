"""A starting point for a KhonsuGraph data-source plugin in Python.

Copy this folder, change the manifest's `id` and `name`, and replace
`records()` and `check()` with code that reads your system. Everything else
(the protocol, counting, errors) can stay as it is. No dependencies.

As shipped, it reads one JSON file of nodes and edges:

    {"nodes": [{"id": "web-1", "label": "Host", "properties": {"zone": "a"}}],
     "edges": [{"source": "web-1", "target": "db-1", "type": "DEPENDS_ON"}]}

An edge's `id` is optional; without one it is `<source>-[<TYPE>]-><target>`.

The host runs `python3 plugin.py describe|test|sync`; `test` and `sync` read
one JSON request line on stdin, and every answer is one JSON object per line
on stdout. See docs/plugins.md.
"""
import json
import os
import sys

PROTOCOL = 1

# What the source form asks for. `kind` is string, number, bool, file or
# json; add "secret": True to keep a value in the system keychain, where it
# reaches the plugin only as request["secrets"][key].
CONFIG = [
    {"key": "file", "label": "Graph file", "kind": "file", "required": True,
     "help": "A JSON file with a list of nodes and a list of edges"},
]

# Declare every label and type the plugin can send, and everything it does:
# the person approves these before the first sync.
LABELS = []
RELATIONSHIP_TYPES = []
PERMISSIONS = {"read_files": True, "commands": ["python3"]}


def node(id, label, properties=None):
    """A node. `id` must name the same real thing on every sync."""
    return {"type": "node", "id": str(id), "label": label,
            "properties": clean(properties)}


def edge(source, target, rel_type, properties=None, id=None):
    """A relationship between two node IDs this plugin also sends. Give an
    `id` when the same pair can be joined twice by the same type."""
    if id is None:
        id = f"{source}-[{rel_type}]->{target}"
    return {"type": "edge", "id": str(id), "source": str(source),
            "target": str(target), "rel_type": rel_type,
            "properties": clean(properties)}


def clean(properties):
    # Leave a property out rather than sending null.
    return {k: v for k, v in (properties or {}).items() if v is not None}


# ------------------------------------------------- replace from here down


def load(config):
    path = config.get("file")
    if not path or not os.path.isfile(path):
        raise ValueError(f"file not found: {path!r}")
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def check(config, secrets):
    """The cheapest proof that a sync would work; returns a short message."""
    graph = load(config)
    return (f"{len(graph.get('nodes', []))} nodes and "
            f"{len(graph.get('edges', []))} edges in {config['file']}")


def records(config, secrets):
    """Yield node(...) and edge(...) for the whole source, in any order.

    A full sync removes what an earlier sync sent and this one did not, so
    yield everything, or raise Incomplete when part of it could not be read.
    """
    graph = load(config)
    for n in graph.get("nodes", []):
        yield node(n["id"], n["label"], n.get("properties"))
    for e in graph.get("edges", []):
        yield edge(e["source"], e["target"], e["type"], e.get("properties"),
                   e.get("id"))


# ------------------------------------------------- protocol, keep as is


class Incomplete(Exception):
    """Raise from records() after yielding what could be read: the sync is
    kept as partial, removes nothing, and the message is shown as a gap."""


def emit(message):
    sys.stdout.write(json.dumps(message) + "\n")


def describe():
    emit({"type": "describe", "name": "Python template", "version": "0.1.0",
          "description": "A starting point for a data-source plugin in Python",
          "config": CONFIG, "permissions": PERMISSIONS,
          "labels": LABELS, "relationship_types": RELATIONSHIP_TYPES})


def sync(config, secrets):
    nodes = edges = 0
    gaps = []
    try:
        for record in records(config, secrets):
            emit(record)
            if record["type"] == "node":
                nodes += 1
            else:
                edges += 1
            if (nodes + edges) % 1000 == 0:
                emit({"type": "progress", "message": "reading",
                      "current": nodes + edges, "total": None})
    except Incomplete as gap:
        gaps.append(str(gap))
    done = {"type": "done", "nodes": nodes, "edges": edges}
    if gaps:
        done.update(complete=False, gaps=gaps)
    emit(done)


def main():
    operation = sys.argv[1] if len(sys.argv) > 1 else ""
    if operation == "describe":
        return describe()
    request = json.loads(sys.stdin.readline() or "{}")
    config = request.get("config", {})
    secrets = request.get("secrets", {})
    try:
        if operation == "test":
            emit({"type": "test_result", "ok": True,
                  "message": check(config, secrets)})
        elif operation == "sync":
            sync(config, secrets)
        else:
            emit({"type": "error", "message": f"unknown operation {operation!r}"})
    except Exception as err:  # shown to the person, not as a traceback
        emit({"type": "error", "message": f"{type(err).__name__}: {err}"})


if __name__ == "__main__":
    main()
