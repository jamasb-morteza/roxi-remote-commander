"""Real HTTPS local login, consent, PKCE and MCP via separate processes."""
import base64
import hashlib
import json
import sys
import uuid
from pathlib import Path
from urllib.parse import urlparse, parse_qs, unquote
import requests

root = Path(sys.argv[1])
f = json.loads((root / "fixture.json").read_text())
origin = "https://127.0.0.1:55445"
resource = origin + "/api/mcp/projects"
mcp = "https://127.0.0.1:55446"
redirect = "http://127.0.0.1:49191/callback"
s = requests.Session()
s.trust_env = False
s.verify = str(root / "cert.pem")
s.headers["Host"] = "127.0.0.1:55445"
m = requests.Session()
m.trust_env = False
m.verify = s.verify
m.headers["Host"] = "127.0.0.1:55445"
def request(method, url, expected, **kwargs):
    client = m if url.startswith(mcp + "/") else s
    r = client.request(method, url, timeout=10, allow_redirects=False, **kwargs)
    assert r.status_code == expected, (method, url.split("?")[0], r.status_code, expected, r.headers.get("content-type"))
    return r
def csrf():
    return {"Origin": origin, "Sec-Fetch-Site": "same-origin", "X-XSRF-TOKEN": unquote(s.cookies.get("XSRF-TOKEN", ""))}
def rpc(name, args, token, status=200):
    r=request("POST",mcp+"/api/mcp/projects",status,headers={"Authorization":"Bearer "+token,"Accept":"application/json","Content-Type":"application/json"},json={"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})
    if status==200:
        return r.json()["result"]
def success(reply):
    assert not reply.get("isError"), reply.get("content")
    return reply["structuredContent"]
def authorize(scopes):
    state=uuid.uuid4().hex
    request("GET",origin+"/login",200)
    request("POST",origin+"/login",302,headers=csrf(),data={"email":f["email"],"password":f["password"]})
    verifier=uuid.uuid4().hex+uuid.uuid4().hex
    challenge=base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip("=")
    params={"client_id":f["client"],"redirect_uri":redirect,"response_type":"code","state":state,"resource":resource,"scope":" ".join(scopes),"code_challenge_method":"S256","code_challenge":challenge}
    consent=request("GET",origin+"/oauth/authorize",200,headers={"Accept":"application/json"},params=params)
    approval=request("POST",origin+"/oauth/authorize",200,headers={**csrf(),"Accept":"application/json"},json={"authorization":consent.json()["authorization"],"scopes":params["scope"].split()})
    callback=urlparse(approval.json()["redirect_to"])
    fields=parse_qs(callback.query)
    assert fields["state"]==[state]
    code=fields["code"][0]
    exchange={"client_id":f["client"],"grant_type":"authorization_code","redirect_uri":redirect,"resource":resource,"code":code,"code_verifier":verifier}
    tokens=request("POST",origin+"/oauth/token",200,data=exchange).json()
    token=tokens["access_token"]
    assert token.startswith("roximcp_")
    return tokens, params
if "--process-token-only" in sys.argv:
    tokens, _=authorize(["projects.read","jobs.read","jobs.submit","jobs.cancel","process.request"])
    # The fixture caller captures this value through a private pipe, never a log.
    sys.stdout.write(tokens["access_token"])
    sys.exit(0)
if "--certificate-management" in sys.argv:
    # Reuse the actual authenticated browser session for each fixture user.
    # Do not bypass the login throttle or share cookies between users.
    cookie_file=root/"session.json"
    if cookie_file.exists():
        s.cookies.update(json.loads(cookie_file.read_text()))
    else:
        request("GET",origin+"/login",200)
        request("POST",origin+"/login",302,headers=csrf(),data={"email":f["email"],"password":f["password"]})
    org=str(uuid.UUID(f["organization"]))
    if f["action"]=="approve":
        path=f"/organizations/{org}/certificates/approve"
        data={"request_json":json.dumps(f["request"])}
    elif f["action"]=="revoke":
        device=str(uuid.UUID(f["device"]))
        fingerprint=f["fingerprint"]
        assert len(fingerprint)==64 and all(c in "0123456789abcdef" for c in fingerprint)
        path=f"/organizations/{org}/certificates/{device}/{fingerprint}/revoke"
        data={}
    else:
        raise AssertionError("unknown fixture operation")
    response=request("POST",origin+path,f["status"],headers=csrf(),data=data)
    if f["status"]==302:
        assert response.headers["Location"].endswith(f"/organizations/{org}/monitoring")
    cookie_file.write_text(json.dumps(s.cookies.get_dict()))
    cookie_file.chmod(0o600)
    print("PASS: certificate management HTTP",f["action"],f["status"])
    sys.exit(0)
if "--revoke-fixture-device" in sys.argv:
    request("GET",origin+"/login",200)
    request("POST",origin+"/login",302,headers=csrf(),data={"email":f["email"],"password":f["password"]})
    device = str(uuid.UUID((root/"revoke-device-id").read_text().strip()))
    request("POST",origin+f"/organizations/{f['organization']}/devices/{device}/revoke",302,headers=csrf())
    print("PASS: authenticated fixture owner revoked its own device")
    sys.exit(0)
if "--after-restart" in sys.argv:
    state = json.loads((root / "restart-fixture.json").read_text())
    s.cookies.update(state["cookies"])
    request("GET",origin+"/oauth/authorize",200,headers={"Accept":"application/json"},params=state["params"])
    rpc("list_projects",{},state["revoked_token"],401)
    if "--keep-restart-fixture" not in sys.argv:
        (root / "restart-fixture.json").unlink()
    print("PASS: restarted Web retained authenticated database session; restarted MCP rejected revoked token")
    sys.exit(0)
request("GET",mcp+"/login",404)
request("POST",origin+"/api/mcp/projects",404,json={})
tokens, params=authorize(["projects.read","jobs.read","jobs.submit","jobs.cancel"])
token=tokens["access_token"]
projects=success(rpc("list_projects",{},token))["projects"]
assert [p["id"] for p in projects]==[f["project"]]
assert rpc("get_project_context",{"organization_id":f["other_organization"],"project":f["other_project"]},token)["isError"]
args={"organization_id":f["organization"],"project":f["project"],"machine":"dev","workspace":"Source","request_id":str(uuid.uuid4()),"path":"README.md"}
job=success(rpc("read_file",args,token))["intent"]
assert job["state"]=="pending_approval"
assert success(rpc("read_file",args,token))["intent"]["id"]==job["id"]
target={"organization_id":f["organization"],"project_id":f["project"],"job_id":job["id"]}
assert success(rpc("get_job_result",target,token))["status"]["state"]=="pending_approval"
assert success(rpc("cancel_job",target,token))["state"]=="cancelled"
new=request("POST",origin+"/oauth/token",200,data={"client_id":f["client"],"grant_type":"refresh_token","refresh_token":tokens["refresh_token"],"resource":resource}).json()
rpc("list_projects",{},token,401)
success(rpc("list_projects",{},new["access_token"]))
request("POST",origin+"/oauth/revoke",200,data={"client_id":f["client"],"token":new["access_token"]})
rpc("list_projects",{},new["access_token"],401)
(root/"accepted-job").write_text(job["id"])
# Private disposable data, never printed. The restart test checks database
# persistence of the browser session and revoked token denial.
(root/"restart-fixture.json").write_text(json.dumps({"cookies":s.cookies.get_dict(),"params":params,"revoked_token":new["access_token"]}))
print("PASS: real login, consent, PKCE, cross-organization denial, MCP request/replay/result/cancel, refresh and revoke")
