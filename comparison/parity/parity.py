"""Sends one fixed list of requests to a running server and prints a normalized transcript.

    python3 parity.py http://localhost:3000 > golden.txt

Run it against a fresh database each time; diff the transcripts of two servers.
"""
import json
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

BASE = sys.argv[1].rstrip("/") + "/api"
ADMIN = {"Authorization": "Bearer demo-token"}
TR = {"Accept-Language": "tr-TR, en;q=0.5"}
KEPT = ["content-type", "content-language", "x-kervan-cache", "allow", "retry-after",
        "x-ratelimit-limit", "x-ratelimit-remaining"]
TS = re.compile(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?(Z|[+-]\d\d:\d\d)")


def q(obj):
    return urllib.parse.quote(json.dumps(obj, separators=(",", ":")))


def call(method, path, body=None, headers=None, raw=None):
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    req = urllib.request.Request(BASE + path, data=data, method=method)
    if data is not None:
        req.add_header("Content-Type", "application/json")
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req) as res:
            status, hdrs, text = res.status, res.headers, res.read().decode()
    except urllib.error.HTTPError as err:
        status, hdrs, text = err.code, err.headers, err.read().decode()
    shown = {k: hdrs.get(k) for k in KEPT if hdrs.get(k) is not None}
    if "retry-after" in shown:
        shown["retry-after"] = "<n>" if 0 < int(shown["retry-after"]) <= 60 else shown["retry-after"]
    if "content-type" in shown:
        shown["content-type"] = shown["content-type"].split(";")[0]
    try:
        payload = json.dumps(json.loads(text), ensure_ascii=False, sort_keys=False)
    except ValueError:
        payload = text
    payload = TS.sub("<ts>", payload)
    print(f"{method} {urllib.parse.unquote(path)}")
    print(f"  {status} {json.dumps(shown, sort_keys=True)}")
    print(f"  {payload}")
    return status, text


def main():
    # health, unknown URL, wrong method
    call("GET", "/health")
    call("GET", "/nope")
    call("PATCH", "/health")

    # users: sign up, validation (en + tr), unknown keys are ignored here, uniqueness
    call("POST", "/users", {"email": "Ada@Example.COM", "name": "Ada", "age": 36})
    call("POST", "/users", {"email": "grace@example.com", "name": "Grace"})
    call("POST", "/users", {"email": "linus@example.com", "name": "Linus", "age": 55, "zzz": 1})
    call("POST", "/users", {"email": "ada@example.com", "name": "Ada Two"})
    call("POST", "/users", {"email": "x", "name": "A", "age": 5})
    call("POST", "/users", {"email": "x", "name": "A", "age": 5}, TR)
    call("POST", "/users", {"name": 5, "age": "old", "email": None})
    call("POST", "/users", {"name": "N" * 60, "email": "a@b.co", "age": 3.5})
    call("POST", "/users", {"name": "  ", "email": "a@b", "age": 99999999999})
    call("POST", "/users", [1, 2])
    call("POST", "/users", raw=b"{not json")
    call("POST", "/users", {}, {"Accept-Language": "fr"})

    # users: list (public view), pages, closed parameters
    call("GET", "/users")
    call("GET", "/users?page=2&per_page=2")
    call("GET", "/users?page=abc&per_page=1")
    call("GET", "/users?per_page=500")
    call("GET", "/users?per_page=0")
    call("GET", "/users?sort=name")
    call("GET", "/users?fields=name")
    call("GET", "/users?q=" + q({"name": "Ada"}))
    call("GET", "/users?with=posts")
    call("GET", "/users?other=1")

    # posts: insert (write preset: reject unknown, must_exist author)
    call("POST", "/posts", {"user_id": 1, "title": "Hello rust", "body": "First rust post", "published": True})
    call("POST", "/posts", {"user_id": 1, "title": "Draft about Rust", "body": "secret", "published": False})
    call("POST", "/posts", {"user_id": 2, "title": "Grace on compilers", "body": "compilers and rust", "published": True})
    call("POST", "/posts", {"user_id": 2, "title": "Zebra notes", "body": "nothing here 50%", "published": True})
    call("POST", "/posts", {"user_id": 3, "title": "Linus kernel", "body": "kernel rusty", "published": True})
    call("POST", "/posts", {"user_id": 99, "title": "Hel", "body": "b", "x": 1})
    call("POST", "/posts", {"user_id": 99, "title": "Hel", "body": "b"})
    call("POST", "/posts", {"user_id": "1", "title": "Hi", "published": "yes"})
    call("POST", "/posts", {"user_id": 99, "title": "Hel", "body": "b"}, TR)
    call("POST", "/posts", {"title": "T" * 201, "body": "", "published": None})

    # posts: list
    call("GET", "/posts")
    call("GET", "/posts?with=author")
    call("GET", "/posts?with=author{name}")
    call("GET", "/posts?with=writer")
    call("GET", "/posts?with=author,author")
    call("GET", "/posts?with=author%7B")
    call("GET", "/posts?fields=id,title")
    call("GET", "/posts?fields=body")
    call("GET", "/posts?fields=nope")
    call("GET", "/posts?fields=title&with=author")
    call("GET", "/posts?sort=title")
    call("GET", "/posts?sort=-title,created_at")
    call("GET", "/posts?sort=body")
    call("GET", "/posts?sort=title,-title")
    call("GET", "/posts?per_page=2&page=2")
    call("GET", "/posts?per_page=51")
    call("GET", "/posts?q=" + q({"title.$like": "*rust*"}))
    call("GET", "/posts?q=" + q({"title.$like": "*50%*"}))
    call("GET", "/posts?q=" + q({"title.$notLike": "Z*"}))
    call("GET", "/posts?q=" + q({"title.$not": "Zebra notes"}))
    call("GET", "/posts?q=" + q({"user_id": 2}))
    call("GET", "/posts?q=" + q({"user_id.$not": 2}))
    call("GET", "/posts?q=" + q({"user_id": "2"}))
    call("GET", "/posts?q=" + q({"user_id.$gt": 1}))
    call("GET", "/posts?q=" + q({"user_id": None}))
    call("GET", "/posts?q=" + q({"title.$gt": None}))
    call("GET", "/posts?q=" + q({"title.$foo": 1}))
    call("GET", "/posts?q=" + q({"body": "x"}))
    call("GET", "/posts?q=" + q({"nope": "x"}))
    call("GET", "/posts?q=" + q({"author.name": "Grace"}) + "&with=author")
    call("GET", "/posts?q=" + q({"author.email": "x"}))
    call("GET", "/posts?q=" + q({"title.$like": 5}))
    call("GET", "/posts?q=" + q({"title.$like": "Z*", "$or.user_id": 1}))
    call("GET", "/posts?q=" + q({"title.$like": "Z*", "$or.user_id": 1, "user_id": 3}))
    call("GET", "/posts?q=" + q([{"user_id": 3}, [{"$or.title": "Hello rust"}, {"user_id": 1}]]))
    call("GET", "/posts?q=" + q([]))
    call("GET", "/posts?q=" + q(5))
    call("GET", "/posts?q=" + q([[[[[[{"user_id": 1}]]]]]]))
    call("GET", "/posts?q=" + q({f"$or.user_id": 1, **{f"user_id{i}": 1 for i in range(0)}}))
    call("GET", "/posts?q=" + q([{"user_id": i} for i in range(41)]))
    call("GET", "/posts?q=" + q({"ti tle": 1}))
    call("GET", "/posts?q=" + q({"a.b.c": 1}))
    call("GET", "/posts?q=%7Bbad")
    call("GET", "/posts?trashed=true")

    # posts: show, update, patch
    call("GET", "/posts/1")
    call("GET", "/posts/1?with=author")
    call("GET", "/posts/2")
    call("GET", "/posts/999")
    call("GET", "/posts/abc")
    call("PUT", "/posts/1", {"title": "Hello again rust", "body": "Updated body", "published": True})
    call("PUT", "/posts/1", {"title": "Hi"})
    call("PUT", "/posts/1", {"title": "Hello", "body": "x", "user_id": 2})
    call("PATCH", "/posts/1", {"title": "Hello patched rust"})
    call("PATCH", "/posts/1", {"title": "No"})
    call("PATCH", "/posts/2", {"published": True})
    call("PATCH", "/posts/999", {"title": "Nope nope"})

    # posts: search
    call("GET", "/posts/search?text=rust")
    call("GET", "/posts/search?text=rusty")
    call("GET", "/posts/search?text=compilers%20rust")
    call("GET", "/posts/search?text=rust&q=" + q({"user_id": 2}))
    call("GET", "/posts/search?text=rust&sort=-created_at")
    call("GET", "/posts/search?text=rust&with=author")
    call("GET", "/posts/search?text=rust&fields=id,title")
    call("GET", "/posts/search")
    call("GET", "/posts/search?text=" + "a" * 300)
    call("GET", "/posts/search?text=rust&q=" + q({"title": "x"}))

    # users: show with posts (drafts for admins only), update, patch
    call("GET", "/users/1")
    call("GET", "/users/1?with=posts")
    call("GET", "/users/1?with=posts", headers=ADMIN)
    call("GET", "/users/1?with=posts{title}")
    call("GET", "/users/1?with=posts{body}")
    call("GET", "/users/1?with=posts{nope}")
    call("GET", "/users/999")
    call("GET", "/users/0x1")
    call("PUT", "/users/2", {"name": "Grace Hopper", "age": 85, "email": "no@change.com"})
    call("PUT", "/users/2", {"age": 20})
    call("PATCH", "/users/2", {"age": 86})
    call("PATCH", "/users/2", {"age": 200}, TR)

    # nested posts
    call("POST", "/users/3/posts", {"title": "Nested post", "body": "under linus", "published": True})
    call("POST", "/users/3/posts", {"title": "Nested draft", "body": "draft", "user_id": 1})
    call("POST", "/users/999/posts", {"title": "Nested post", "body": "x"})
    call("POST", "/users/abc/posts", {"title": "Nested post", "body": "x"})
    call("GET", "/users/3/posts")
    call("GET", "/users/999/posts")
    call("GET", "/users/3/posts?sort=title")

    # deletes: admin only, soft delete, force delete, a user with posts
    call("DELETE", "/posts/4")
    call("DELETE", "/posts/4", headers={"Authorization": "Bearer wrong"})
    call("DELETE", "/posts/4", headers=ADMIN)
    call("GET", "/posts/4")
    call("DELETE", "/posts/4", headers=ADMIN)
    call("GET", "/posts/search?text=zebra")
    call("PATCH", "/posts/4", {"title": "Back again"})
    call("DELETE", "/posts/4/force", headers=ADMIN)
    call("DELETE", "/posts/4/force", headers=ADMIN)
    call("DELETE", "/users/2", headers=ADMIN)
    call("DELETE", "/posts/3/force", headers=ADMIN)
    call("DELETE", "/users/2", headers=ADMIN)
    call("GET", "/users/2")
    call("DELETE", "/users/2")

    # tags: cached list, upsert, writes clear the cache
    call("GET", "/tags")
    call("GET", "/tags")
    call("GET", "/tags", headers=TR)
    call("POST", "/tags", {"name": "rust"})
    call("GET", "/tags")
    call("PUT", "/tags", {"name": "rust"})
    call("PUT", "/tags", {"name": "web"})
    call("PUT", "/tags", {})
    call("PUT", "/tags", {"name": "x"}, TR)
    call("POST", "/tags", {"name": "rust"})
    call("GET", "/tags")
    call("GET", "/tags?page=1")
    call("GET", "/tags")
    call("GET", "/tags/1")
    call("PATCH", "/tags/1", {"name": "rustlang"})
    call("GET", "/tags")
    call("PUT", "/tags/2", {"name": "webdev"})
    call("DELETE", "/tags/2")
    call("DELETE", "/tags/2", headers=ADMIN)
    call("GET", "/tags")

    # rate limit: 20 sign-ups per minute per client (3 so far)
    for i in range(18):
        status, _ = call("POST", "/users", {"email": f"u{i}@example.com", "name": f"User {i}"})
    call("POST", "/users", {"email": "late@example.com", "name": "Late"})

    # the docs
    status, text = call_doc("/openapi.json")
    doc = json.loads(text)
    for path, ops in doc["paths"].items():
        for method, op in ops.items():
            if method == "parameters":
                continue
            params = sorted(p.get("name") for p in op.get("parameters", []) + ops.get("parameters", []))
            body = "body" if "requestBody" in op else ""
            print(f"  {method.upper()} {path} {sorted(op['responses'])} {params} {body} {op.get('security', '')}")
    call_doc("/docs")


def call_doc(path):
    req = urllib.request.Request(BASE + path)
    with urllib.request.urlopen(req) as res:
        print(f"GET {path}\n  {res.status} {res.headers.get('content-type', '').split(';')[0]}")
        return res.status, res.read().decode()


if __name__ == "__main__":
    main()
