"""Disposable provider acceptance driver, not a production OAuth implementation."""
import base64
import hashlib
import html.parser
import http.cookiejar
import json
import os
from pathlib import Path
import secrets
import ssl
import sys
import urllib.error
import urllib.parse
import urllib.request

ROOT = Path(os.environ["ROXI_QA_IDP_DIR"])
ISSUER = os.environ["ROXI_QA_ISSUER"]
RESOURCE = os.environ["ROXI_QA_RESOURCE"]
CLIENT = "roxi-mcp-qa"
INTROSPECTOR = "roxi-resource-qa"
REDIRECT = "http://127.0.0.1:49191/callback"
SCOPES = ["projects.read", "jobs.read", "jobs.submit", "jobs.cancel"]


def prepare():
    secret = secrets.token_hex(32)
    password = secrets.token_urlsafe(32)
    (ROOT / "fixture.json").write_text(json.dumps({"secret": secret, "password": password}))
    def audience(name, config):
        return {"name": name, "protocol": "openid-connect", "protocolMapper": "oidc-audience-mapper",
                "config": {**config, "access.token.claim": "true", "id.token.claim": "false",
                           "introspection.token.claim": "true"}}
    realm = {
        "realm": "roxi-qa", "enabled": True, "sslRequired": "all",
        "accessTokenLifespan": 300, "registrationAllowed": False,
        "users": [{"username": "fixture-user", "enabled": True, "email": "fixture@example.invalid",
                   "emailVerified": True, "firstName": "Fixture", "lastName": "User",
                   "credentials": [{"type": "password", "value": password, "temporary": False}]}],
        "clientScopes": [{"name": scope, "protocol": "openid-connect",
                          "attributes": {"include.in.token.scope": "true"}} for scope in SCOPES],
        "clients": [
            {"clientId": CLIENT, "enabled": True, "publicClient": True,
             "standardFlowEnabled": True, "directAccessGrantsEnabled": False,
             "implicitFlowEnabled": False, "redirectUris": [REDIRECT],
             "attributes": {"pkce.code.challenge.method": "S256"},
             "optionalClientScopes": SCOPES,
              "protocolMappers": [
                 {"name": "stable subject", "protocol": "openid-connect", "protocolMapper": "oidc-sub-mapper",
                  "config": {"access.token.claim": "true", "introspection.token.claim": "true"}},
                 audience("resource", {"included.custom.audience": RESOURCE}),
                 audience("introspection-client", {"included.client.audience": INTROSPECTOR})]},
            {"clientId": INTROSPECTOR, "enabled": True, "publicClient": False,
             "secret": secret, "clientAuthenticatorType": "client-secret",
             "standardFlowEnabled": False, "directAccessGrantsEnabled": False,
             "implicitFlowEnabled": False, "serviceAccountsEnabled": False},
        ],
    }
    (ROOT / "kc/data/import/roxi-qa-realm.json").write_text(json.dumps(realm))


class LoginForm(html.parser.HTMLParser):
    def __init__(self):
        super().__init__()
        self.action = None

    def handle_starttag(self, tag, attrs):
        values = dict(attrs)
        if tag == "form" and values.get("id") == "kc-form-login":
            self.action = values.get("action")


class StopCallback(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if newurl.startswith(REDIRECT + "?"):
            return None
        if not newurl.startswith(ISSUER + "/"):
            raise RuntimeError("Unexpected identity-provider redirect")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def opener():
    return urllib.request.build_opener(
        urllib.request.ProxyHandler({}), StopCallback(),
        urllib.request.HTTPSHandler(context=ssl.create_default_context(cafile=os.environ["ROXI_QA_CA"])),
        urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()),
    )


def post_json(client, url, fields, basic=None):
    data = urllib.parse.urlencode(fields).encode()
    headers = {"Accept": "application/json", "Content-Type": "application/x-www-form-urlencoded"}
    if basic:
        headers["Authorization"] = "Basic " + base64.b64encode(basic.encode()).decode()
    req = urllib.request.Request(url, data=data, headers=headers)
    with client.open(req, timeout=10) as response:
        return json.load(response)


def code_flow(client, metadata, scope, correct=True, replay=False):
    verifier = secrets.token_urlsafe(48)
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip("=")
    state = secrets.token_urlsafe(24)
    params = {"client_id": CLIENT, "response_type": "code", "redirect_uri": REDIRECT,
              "scope": scope, "state": state, "code_challenge": challenge,
              "code_challenge_method": "S256", "resource": RESOURCE, "prompt": "login"}
    with client.open(metadata["authorization_endpoint"] + "?" + urllib.parse.urlencode(params), timeout=10) as response:
        parser = LoginForm()
        parser.feed(response.read().decode())
    assert parser.action and parser.action.startswith(ISSUER + "/"), "Expected local login form"
    creds = json.loads((ROOT / "fixture.json").read_text())
    form = urllib.parse.urlencode({"username": "fixture-user", "password": creds["password"]}).encode()
    try:
        client.open(urllib.request.Request(parser.action, data=form), timeout=10)
        raise AssertionError("Expected callback redirect")
    except urllib.error.HTTPError as error:
        assert error.code in (302, 303), "Unexpected login status"
        location = error.headers["Location"]
    assert location.startswith(REDIRECT + "?"), "Wrong redirect target"
    query = urllib.parse.parse_qs(urllib.parse.urlsplit(location).query)
    assert query.get("state") == [state] and len(query.get("code", [])) == 1, "Invalid callback"
    fields = {"grant_type": "authorization_code", "client_id": CLIENT, "redirect_uri": REDIRECT,
              "code": query["code"][0], "code_verifier": verifier if correct else secrets.token_urlsafe(48),
              "resource": RESOURCE}
    if not correct:
        try:
            post_json(client, metadata["token_endpoint"], fields)
        except urllib.error.HTTPError as error:
            assert error.code == 400
            return None
        raise AssertionError("Incorrect PKCE verifier was accepted")
    tokens = post_json(client, metadata["token_endpoint"], fields)
    # Replaying an authorization code can invalidate the issued session.
    # Exercise it only on a throwaway authorization, not the acceptance token.
    if replay:
        try:
            post_json(client, metadata["token_endpoint"], fields)
        except urllib.error.HTTPError as error:
            assert error.code == 400
        else:
            raise AssertionError("Authorization code replay succeeded")
    return tokens


def inspect(client, token):
    creds = json.loads((ROOT / "fixture.json").read_text())
    return post_json(client, ISSUER + "/protocol/openid-connect/token/introspect",
                     {"token": token, "token_type_hint": "access_token"}, INTROSPECTOR + ":" + creds["secret"])


def exchange():
    metadata = json.loads((ROOT / "discovery.json").read_text())
    assert metadata["issuer"] == ISSUER and "S256" in metadata["code_challenge_methods_supported"]
    for field in ("authorization_endpoint", "token_endpoint"):
        assert metadata[field].startswith(ISSUER + "/")
    client = opener()
    code_flow(client, metadata, "openid " + " ".join(SCOPES), correct=False)
    code_flow(opener(), metadata, "openid projects.read", replay=True)
    readonly = code_flow(opener(), metadata, "openid projects.read jobs.read")
    tokens = code_flow(opener(), metadata, "openid " + " ".join(SCOPES))
    for tag, token in [("access", tokens["access_token"]), ("readonly", readonly["access_token"])]:
        claims = inspect(client, token)
        assert claims.get("active") is True, f"Provider reported {tag} inactive; keys={sorted(claims)}"
        assert RESOURCE in claims["aud"] and INTROSPECTOR in claims["aud"]
        assert claims["iss"] == ISSUER
        (ROOT / (tag + ".token")).write_text(token)
        if tag == "access":
            (ROOT / "subject").write_text(claims["sub"])

        # Print only claim names and scope, never credentials/subject/token contents.
        print("Provider introspection:", tag, "claims", sorted(claims), "scope", claims.get("scope"))
    (ROOT / "refresh.token").write_text(tokens["refresh_token"])
    print("Real S256 PKCE exchange, wrong verifier and code replay rejection passed")


def revoke():
    client = opener()
    metadata = json.loads((ROOT / "discovery.json").read_text())
    # Terminate the full-auth user session via its refresh token.
    url = metadata["end_session_endpoint"]
    data = urllib.parse.urlencode({"client_id": CLIENT, "refresh_token": (ROOT / "refresh.token").read_text()}).encode()
    with client.open(urllib.request.Request(url, data=data), timeout=10) as response:
        assert response.status in (200, 204)
    assert inspect(client, (ROOT / "access.token").read_text()).get("active") is False
    print("Provider session logout invalidated the access token")


if __name__ == "__main__":
    {"prepare": prepare, "exchange": exchange, "revoke": revoke}[sys.argv[1]]()
