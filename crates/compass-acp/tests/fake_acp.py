#!/usr/bin/env python3
"""A tiny ACP server for the compass-ai integration check."""
import json
import sys

for line in sys.stdin:
    if not line.strip():
        continue
    request = json.loads(line)
    method = request.get("method")
    reply = {"jsonrpc": "2.0", "id": request.get("id")}
    if method == "initialize":
        reply["result"] = {
            "protocolVersion": 1,
            "agentInfo": {"name": "fake", "version": "1"},
            "capabilities": {},
        }
    elif method == "session/new":
        reply["result"] = {"sessionId": "fake-session"}
    elif method == "session/load":
        reply["result"] = {"sessionId": "fake-session"}
    elif method == "session/prompt":
        if "STALL" in json.dumps(request):
            continue
        answer = (
            '{"kind":"wallpaper","title":"Set wallpaper","detail":"it fits"}'
        )
        update = {
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "fake-session",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": answer},
                },
            },
        }
        sys.stdout.write(json.dumps(update) + "\n")
        sys.stdout.flush()
        reply["result"] = {"stopReason": "end_turn"}
    else:
        reply["error"] = {"code": -32601, "message": "no such method " + str(method)}
    sys.stdout.write(json.dumps(reply) + "\n")
    sys.stdout.flush()
