// Independent Node SDK client against the real Rust HTTPS listener.
// Credentials come from the disposable fixture's private files, never argv.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { randomUUID } from "node:crypto";

const root = process.env.ROXI_QA_IDP_DIR;
const sdk = process.env.ROXI_QA_MCP_SDK_DIR;
assert.equal(JSON.parse(await readFile(join(sdk, "package.json"), "utf8")).version, "1.32.2");
const resource = new URL(process.env.ROXI_QA_RESOURCE);
const issuer = process.env.ROXI_QA_ISSUER;
const clientId = process.env.ROXI_QA_CLIENT_ID;
assert.equal(resource.hostname, "127.0.0.1");
const load = (path) => import(pathToFileURL(join(sdk, "dist/esm/client", path)).href);
const { Client } = await load("index.js");
const { StreamableHTTPClientTransport } = await load("streamableHttp.js");
const { extractWWWAuthenticateParams, discoverOAuthServerInfo, startAuthorization, exchangeAuthorization, refreshAuthorization } = await load("auth.js");

const initial = await fetch(resource, {
  method: "POST",
  headers: { "content-type": "application/json", accept: "application/json, text/event-stream" },
  body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list", params: {} }),
  redirect: "error",
});
assert.equal(initial.status, 401);
const { resourceMetadataUrl } = extractWWWAuthenticateParams(initial);
assert.ok(resourceMetadataUrl);
assert.equal(resourceMetadataUrl.origin, resource.origin);
const discovery = await discoverOAuthServerInfo(resource, { resourceMetadataUrl });
assert.equal(discovery.resourceMetadata.resource, resource.href);
assert.equal(discovery.authorizationServerUrl, issuer);
assert.equal(discovery.authorizationServerMetadata.issuer, issuer);
const authorization = await startAuthorization(discovery.authorizationServerUrl, {
  metadata: discovery.authorizationServerMetadata,
  clientInformation: { client_id: clientId },
  redirectUrl: "http://127.0.0.1:49191/callback",
  scope: "projects.read jobs.read jobs.submit jobs.cancel",
  state: randomUUID(),
  resource,
});
assert.equal(authorization.authorizationUrl.searchParams.get("code_challenge_method"), "S256");
assert.equal(authorization.authorizationUrl.searchParams.get("resource"), resource.href);
assert.equal(authorization.authorizationUrl.searchParams.get("client_id"), clientId);

// Optional first-party test mode: exchange independently approved fixture
// authorization codes using the official client library, over the TLS socket.
let approved;
try {
  approved = JSON.parse(await readFile(join(root, "approved-codes.json"), "utf8"));
} catch (error) {
  if (error.code !== "ENOENT") throw error;
}
const exchangeOptions = {
  metadata: discovery.authorizationServerMetadata,
  clientInformation: { client_id: clientId, token_endpoint_auth_method: "none" },
  resource,
};
async function exchange(code) {
  return exchangeAuthorization(discovery.authorizationServerUrl, {
    ...exchangeOptions,
    authorizationCode: code,
    codeVerifier: approved.verifier,
    redirectUri: "http://127.0.0.1:49191/callback",
  });
}
let fullTokens, limitedTokens;
if (approved) {
  fullTokens = await exchange(approved.full);
  limitedTokens = await exchange(approved.limited);
  assert.ok(fullTokens.refresh_token && limitedTokens.refresh_token);
  assert.ok(fullTokens.access_token.startsWith("roximcp_"));
}
const access = fullTokens?.access_token ?? await readFile(join(root, "access.token"), "utf8");
const limited = limitedTokens?.access_token ?? await readFile(join(root, "readonly.token"), "utf8");
async function connect(token) {
  const client = new Client({ name: "Roxi external SDK QA", version: "1.0.0" });
  const transport = new StreamableHTTPClientTransport(resource, {
    requestInit: { headers: { Authorization: "Bearer " + token }, redirect: "error" },
  });
  await client.connect(transport);
  assert.ok(client.getServerVersion()?.name);
  return client;
}
const full = await connect(access);
const readOnly = await connect(limited);
try {
  const all = await full.listTools();
  assert.equal(all.tools.length, 8);
  const read = all.tools.find((t) => t.name === "read_file");
  assert.deepEqual(read._meta.securitySchemes, [{ type: "oauth2", scopes: ["projects.read", "jobs.submit"] }]);
  assert.equal(read.annotations.readOnlyHint, false);
  assert.equal((await readOnly.listTools()).tools.length, 5);
  const projects = await full.callTool({ name: "list_projects", arguments: {} });
  assert.equal(projects.isError, false);
  assert.equal(projects.structuredContent.projects[0].id, process.env.ROXI_QA_PROJECT);
  const input = {
    organization_id: process.env.ROXI_QA_ORGANIZATION,
    project: process.env.ROXI_QA_PROJECT,
    machine: "dev",
    workspace: "Source",
    request_id: randomUUID(),
    path: "README.md",
  };
  const submit = await full.callTool({ name: "read_file", arguments: input });
  assert.equal(submit.isError, false);
  assert.equal(submit.structuredContent.intent.state, "pending_approval");
  const replay = await full.callTool({ name: "read_file", arguments: input });
  assert.equal(replay.structuredContent.intent.id, submit.structuredContent.intent.id);
  const job = { organization_id: input.organization_id, project_id: input.project, job_id: submit.structuredContent.intent.id };
  const pending = await readOnly.callTool({ name: "get_job_result", arguments: job });
  assert.equal(pending.structuredContent.status.state, "pending_approval");
  await assert.rejects(() => readOnly.callTool({ name: "cancel_job", arguments: job }));
  const canceled = await full.callTool({ name: "cancel_job", arguments: job });
  assert.equal(canceled.structuredContent.state, "cancelled");
  const raw = await fetch(resource, { method: "POST", headers: { Authorization: "Bearer " + access, "content-type": "application/json" }, body: JSON.stringify({jsonrpc:"2.0",id:2,method:"tools/list",params:{}}) });
  assert.equal(raw.status, 200);
  const descriptor = (await raw.json()).result.tools.find((t) => t.name === "read_file");
  assert.deepEqual(descriptor.securitySchemes, descriptor._meta.securitySchemes);
  const wrongEndpoint = await fetch(new URL("/api/mcp", resource), { method: "POST", headers: { Authorization: "Bearer " + access, "content-type": "application/json" }, body: JSON.stringify({jsonrpc:"2.0",id:3,method:"tools/list",params:{}}) });
  assert.equal(wrongEndpoint.status, 404);
  if (approved) {
    const renewed = await refreshAuthorization(discovery.authorizationServerUrl, {
      ...exchangeOptions, refreshToken: fullTokens.refresh_token,
    });
    assert.notEqual(renewed.access_token, fullTokens.access_token);
    assert.notEqual(renewed.refresh_token, fullTokens.refresh_token);
    const fresh = await connect(renewed.access_token);
    try {
      assert.equal((await fresh.listTools()).tools.length, 8);
    } finally { await fresh.close(); }
    const old = await fetch(resource, {
      method: "POST",
      headers: { Authorization: "Bearer " + access, "content-type": "application/json" },
      body: JSON.stringify({jsonrpc:"2.0",id:4,method:"tools/list",params:{}}),
    });
    assert.equal(old.status,401);
    for (const token of [renewed.access_token,limitedTokens.access_token]) {
      const revoked = await fetch(discovery.authorizationServerMetadata.revocation_endpoint, {
        method:"POST",body:new URLSearchParams({client_id:clientId,token}),
      });
      assert.equal(revoked.status,200);
      const denied = await fetch(resource, {
        method:"POST",headers:{Authorization:"Bearer "+token,"content-type":"application/json"},
        body: JSON.stringify({jsonrpc:"2.0",id:5,method:"tools/list",params:{}}),
      });
      assert.equal(denied.status,401);
    }
    console.log("Independent SDK: approved-code PKCE exchange, token refresh, old-token denial and revocation passed.");
  }
  console.log("External MCP SDK 1.32.2: real HTTPS discovery, initialize, scoped tools, pending read, replay, polling and cancellation passed.");
} finally {
  await full.close();
  await readOnly.close();
}
