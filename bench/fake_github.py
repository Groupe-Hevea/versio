#!/usr/bin/env python3
"""A fake GitHub GraphQL API for the smart level benchmark of versio (after tests/common/github_api.rs).

Answers the commit history query from a local bare repository, paginated (PAGE commits per page, 100 like GitHub),
honoring 'since' (committer date), with the associated pull requests read from prs.json (oid -> PR).
Usage: fake_github.py BARE_REPO PRS_JSON PORT_FILE   (writes the port it listens on to PORT_FILE)
"""
import heapq, json, os, subprocess, sys, threading, time
from datetime import datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

repo, prs_path, port_file = sys.argv[1:4]
PAGE = int(os.environ.get("PAGE", "100"))
LATENCY = float(os.environ.get("LATENCY_MS", "0")) / 1000   # added to each answer, to model GitHub
prs = json.load(open(prs_path))
graph = {}
for line in subprocess.run(["git", "-C", repo, "log", "--all", "--format=%H %ct %P"], check=True,
                           capture_output=True, text=True).stdout.splitlines():
    oid, ct, *parents = line.split()
    graph[oid] = (int(ct), parents)

cache, lock = {}, threading.Lock()
stats = {"requests": 0, "nodes": 0}

def history(sha, since):
    """Commits reachable from sha with a date >= since, newest first (dates are monotonic in generated repos)."""
    key = (sha, since)
    with lock:
        if key in cache: return cache[key]
    seen, heap, res = {sha}, [(-graph[sha][0], sha)], []
    while heap:
        _, oid = heapq.heappop(heap)
        ct, parents = graph[oid]
        if ct < since: continue
        res.append(oid)
        for p in parents:
            if p not in seen and p in graph:
                seen.add(p); heapq.heappush(heap, (-graph[p][0], p))
    with lock: cache[key] = res
    return res

def node(oid):
    pr = prs.get(oid)
    edges = [{"node": dict(pr, state="MERGED")}] if pr else []
    return {"oid": oid, "associatedPullRequests": {"edges": edges},
            "parents": {"edges": [{"node": {"oid": p}} for p in graph[oid][1]]}}

class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    # One write per response: headers and body in separate segments stall on delayed ACKs (~40 ms a request).
    wbufsize = 1 << 16
    disable_nagle_algorithm = True
    def log_message(self, *a): pass
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        v = body["variables"]
        since = int(datetime.fromisoformat(v["since"].replace("Z", "+00:00")).timestamp())
        allc = history(v["sha"], since)
        after = int(v.get("after") or 0)
        page = allc[after:after + PAGE]
        nxt = after + PAGE
        has = nxt < len(allc)
        resp = json.dumps({"data": {"repository": {"commit": {"history": {
            "pageInfo": {"hasNextPage": has, "endCursor": str(nxt) if has else None},
            "nodes": [node(o) for o in page]}}}}}).encode()
        if LATENCY: time.sleep(LATENCY)
        with lock:
            stats["requests"] += 1; stats["nodes"] += len(page)
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(resp)))
        self.end_headers()
        self.wfile.write(resp)
    def do_GET(self):  # /stats
        resp = json.dumps(stats).encode()
        self.send_response(200); self.send_header("Content-Length", str(len(resp))); self.end_headers()
        self.wfile.write(resp)

srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
with open(port_file, "w") as f: f.write(str(srv.server_address[1]))
srv.serve_forever()
