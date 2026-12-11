# T3 Connect protocol spec (for a third-party Rust client)

Status: reverse-engineered from source, not yet verified on the wire. Each claim cites a file in the
T3 Code monorepo (cloned at commit `6faf584c`, 2026-12-11; the nightly tag
`v0.1.16-nightly.20261210.6017` is the version installed here, and its bundled JS matches this
source). Paths are relative to the repo root unless they say otherwise. Effect RPC internals come
from `effect@4.2.0` (`effect/src/unstable/rpc/*`).

Secrets: no tokens, keys or cookies appear in this document. The only literal identifiers are
public build constants: the relay URL, the Clerk publishable key and the public OAuth client id.

---

## 0. Architecture in one picture

```
 Rust client                         relay.t3.codes (Cloudflare Worker)        T3 server (your desktop)
 -----------                         ----------------------------------        ------------------------
 Clerk sign-in --> Clerk session JWT (template "t3-relay", aud "t3-code-relay")
   |
   |-- GET  /v1/environments (Bearer Clerk JWT) ------> list of linked environments + endpoint URLs
   |-- POST /v1/client/dpop-token (token exchange, DPoP) -> relay DPoP access token (30 min)
   |-- POST /v1/environments/{id}/connect (DPoP) -----> relay asks host to mint a bootstrap
   |                                                    credential bound to the client key
   |<-- {endpoint{httpBaseUrl,wsBaseUrl}, credential, expiresAt}
   |
   |== direct HTTPS to the environment's Cloudflare tunnel hostname (relay is NOT in the data path) ==
   |-- GET  {httpBaseUrl}/.well-known/t3/environment  (descriptor, unauthenticated)
   |-- POST {httpBaseUrl}/oauth/token (bootstrap -> environment DPoP access token, about 1 h)
   |-- POST {httpBaseUrl}/api/auth/websocket-ticket/rpc (DPoP) -> one-shot ticket (5 min)
   |-- WSS  {wsBaseUrl}/ws?orchestrationProtocol=2&wsTicket=..&dpop=..   Effect RPC (JSON)
          -> server.getConfig, orchestration.subscribeShell (threads + projects stream)
```

Source: `docs/internals/06_t3-connect.md`, `docs/internals/05_remote.md`, `infra/relay/README.md`.
The relay is only the control plane. TLS protects the data: the tunnel is cloudflared, run in PQ
mode. There is no application-level end-to-end encryption on the client side. (Relay-to-host JWTs
use Ed25519, but a client never sees them.)

---

## 1. Authentication

There are three token layers. Each is narrower than the one before it.

| Layer | Issuer | Format | Lifetime | Used for |
|---|---|---|---|---|
| A. Clerk session JWT | `https://clerk.t3.codes` (Clerk FAPI) | RS256 JWT, template `t3-relay`, `aud: "t3-code-relay"` | Short (Clerk default about 60 s; **verify**) | Bearer to relay; `subject_token` for the relay DPoP exchange |
| B. Relay DPoP access token | `https://relay.t3.codes` | Opaque or JWT, `token_type: "DPoP"` | 30 min | `/v1/environments/{id}/connect` and `/status` |
| C. Environment bootstrap credential | the host, via the relay | opaque string | 2 min (10 min with device approval) | `subject_token` at host `/oauth/token` |
| D. Environment DPoP access token | the host | opaque, `token_type: "DPoP"` | about 1 h; never renewed on the host | ws-ticket, HTTP API, WS upgrade |

### 1.1 Public build constants

From `apps/server/dist/relayTracing-*.mjs` and `apps/desktop/dist-electron/main.cjs` in the installed
app. These are public: they ship in every build.

| Name | Value |
|---|---|
| Relay URL | `https://relay.t3.codes` |
| Clerk publishable key | `pk_live_Y2xlcmsudDMuY29kZXMk` (base64 of `clerk.t3.codes$`) |
| Clerk FAPI | `https://clerk.t3.codes` |
| Clerk JWT template | `t3-relay` |
| Hosted web app | `https://app.t3.codes` (nightly: `https://nightly.app.t3.codes`) |
| Clerk accounts sign-in | `https://accounts.t3.codes/sign-in` |
| CLI OAuth public client id | `hzxSgY2cH10sDU2r` (PKCE, no secret) |
| CLI OAuth redirect | `http://127.0.0.1:34338/callback` |

`docs/operations/02_connect-setup.md` gives the Clerk dashboard setup:

> JWT template `t3-relay` ... claims `{ "aud": "t3-code-relay" }`
> Desktop SSO redirect URLs `t3code://app/`, `t3code-dev://app/`; Android `clerk://com.t3tools.t3code.callback`

### 1.2 Which Clerk token the relay accepts (critical)

`infra/relay/src/http/Api.ts` contains two different verifiers:

- **Bearer endpoints** (`GET /v1/environments`, `/v2/client/devices`, ...) use
  `verifyRelayClientBearerToken`. It accepts **either** a Clerk session JWT with `aud`
  `t3-code-relay` **or** a Clerk OAuth access token (`acceptsToken: "oauth_token"`), such as the
  CLI PKCE token.
- **`POST /v1/client/dpop-token`** (`exchangeDpopAccessToken`) calls only `verifyClerkBearerToken`
  plus the audience check. It accepts **only a Clerk session JWT** from template `t3-relay`.

Consequence: the CLI OAuth token (section 1.4) can **list** environments, but it cannot obtain a relay
DPoP token, so it cannot **connect**. To reach live data, a Rust client needs a Clerk **session**,
from which it mints `t3-relay` JWTs. Section 1.3 covers how.

### 1.3 Obtaining a Clerk session JWT (template `t3-relay`)

The desktop app uses `@clerk/electron` 0.1.25 in Clerk **Native API** mode. Evidence from the
installed bundle (`ElectronManagedAuthShell-*.js`):

- Every FAPI request carries the query parameters `_is_native=1`,
  `__clerk_api_version=2026-11-18` and `_clerk_js_version=6.50.1` (the Electron SDK also adds
  `_electron_sdk_version`).
- Native auth needs no cookies. The client sends `Authorization: Bearer <client JWT>` and replaces
  its stored client JWT with the `Authorization` **response** header whenever one is present.
- It mints the template JWT with
  `POST https://clerk.t3.codes/v1/client/sessions/{session_id}/tokens/t3-relay`
  (append `debug=skip_cache` to force a fresh token). The response is `{"jwt": "<JWT>", ...}`.
- The desktop stores its client JWT under the key `__clerk_client_jwt` in
  `~/.t3/userdata/clerk/clerk-tokens.json`. The value is prefixed `enc:` and encrypted with
  Electron `safeStorage` (libsecret or kwallet on Linux; 712 characters here; value not inspected).

The public Clerk environment (`GET https://clerk.t3.codes/v1/environment`, unauthenticated, fetched
once) reports:

- First factors: `email_code` and `passkey`, plus OAuth `apple`, `github`, `google` and
  `microsoft`. **Password is not enabled.**
- `native_settings.api_enabled: true`, `single_session_mode: true`.
- Captcha (Turnstile) applies to **sign-up** only. Native device attestation is off.

**Recommended path for a Rust client: Clerk Native email-code sign-in** (standard Clerk FAPI, Native mode):

1. `POST https://clerk.t3.codes/v1/client?_is_native=1&__clerk_api_version=2026-11-18`
   creates a client. Save the `Authorization` response header as `client_jwt`.
2. `POST /v1/client/sign_ins?_is_native=1` with the form field `identifier=<email>` and
   `Authorization: <client_jwt>`. The response lists `supported_first_factors[]`; note the
   `email_address_id` of the `email_code` factor and the `sign_in.id`.
3. `POST /v1/client/sign_ins/{sign_in_id}/prepare_first_factor?_is_native=1` with
   `strategy=email_code&email_address_id=<id>`. Clerk emails a code.
4. `POST /v1/client/sign_ins/{sign_in_id}/attempt_first_factor?_is_native=1` with
   `strategy=email_code&code=<6 digits>`. The response has `status: "complete"` and
   `created_session_id`.
5. Persist `client_jwt` (always taking the latest `Authorization` response header) in the OS keyring.
   Whenever a token is needed, call
   `POST /v1/client/sessions/{session_id}/tokens/t3-relay?_is_native=1` and read `jwt`.

Clerk session JWTs are short-lived, so mint a fresh one immediately before every relay call that
needs one. That means `/v1/environments` and `/v1/client/dpop-token`. Nothing else needs the Clerk
token.

Alternatives, all flagged:

- **OAuth SSO in Native mode** (GitHub or Google) needs a redirect URL on the Clerk allowlist. The
  only allowlisted redirects are T3's own app schemes (`t3code://app/`,
  `clerk://com.t3tools.t3code.callback`). Registering those schemes would impersonate the official
  app. Do not do this.
- **Reusing the desktop's stored client JWT** means decrypting the `safeStorage` value from
  `clerk-tokens.json` through libsecret. It works only on the same machine and user, and depends
  on undocumented storage. Treat it as a hack.
- **MCP OAuth on the host tunnel** (`/oauth/mcp/*`, loopback redirects allowed, hosted approval
  when the descriptor advertises `mcpHostedApproval`). It grants **only** `/mcp`; mcp-client
  sessions are rejected on `/ws`. It would let you poll via MCP tools, but it is not T3 Connect's
  WS protocol.

### 1.4 CLI OAuth (PKCE and device flow): for listing only

Source: `apps/server/src/cloud/CliTokenManager.ts`, `apps/server/src/cloud/publicConfig.ts`.

- **Loopback PKCE:**
  1. Generate `verifier = base64url(32 random bytes)`, `challenge = base64url(sha256(verifier))`
     and `state = base64url(16 random bytes)`.
  2. Listen on `127.0.0.1:34338`.
  3. Open `https://app.t3.codes/connect#state=..&challenge=..&port=34338`. The hosted page
     redirects to `https://clerk.t3.codes/oauth/authorize?client_id=hzxSgY2cH10sDU2r&redirect_uri=http://127.0.0.1:34338/callback&response_type=code&scope=openid profile email offline_access&state=..&code_challenge=..&code_challenge_method=S256`.
  4. Exchange the code at `POST https://clerk.t3.codes/oauth/token` with
     `grant_type=authorization_code&code&redirect_uri&client_id&code_verifier`.
  5. Refresh with `grant_type=refresh_token`.
- **Device flow:** `POST https://clerk.t3.codes/oauth/device_authorization` with
  `client_id&scope`, then poll `/oauth/token` with
  `grant_type=urn:ietf:params:oauth:grant-type:device_code`. Handle `authorization_pending`,
  `slow_down` (add 5 s to the interval), `expired_token` and `access_denied`.

This token works as `Authorization: Bearer` on `GET /v1/environments` but **not** on
`/v1/client/dpop-token` (section 1.2).

### 1.5 DPoP (RFC 9449): exact construction

Source: `packages/client-runtime/src/relay/dpopProof.ts`, `packages/shared/src/dpopCommon.ts`,
`packages/shared/src/dpop.ts`.

- Key: one ES256 (P-256) key pair per client install. Persist it: the relay token, the bootstrap
  credential and the host session are all bound to its thumbprint.
- Proof JWT header:

  ```json
  {"typ":"dpop+jwt","alg":"ES256","jwk":{"kty":"EC","crv":"P-256","x":"<b64url>","y":"<b64url>"}}
  ```
- Proof payload: `{"htm":"POST","htu":"https://host/path","jti":"<uuid v4>","iat":<unix s>,"ath":"<b64url sha256(access token)>"}`.
  - `htu` is normalized by `normalizeDpopHtu`, which strips the query **and** the fragment.
  - `ath` is present whenever the request carries an access token. Omit it on the two token
    exchanges (`/v1/client/dpop-token` and host `/oauth/token`).
  - On the WebSocket upgrade, `ath = b64url(sha256(ticket))` (section 3.4).
- Signature: raw 64-byte `r||s` (JOSE form, not DER), base64url without padding. The host verifies
  with noble `p256`. **Emit low-S signatures** to be safe; the `p256` Rust crate already
  normalizes.
- Thumbprint (RFC 7638): `b64url(sha256('{"crv":"P-256","kty":"EC","x":"..","y":".."}'))`, members
  in exactly that order, with no whitespace.
- Validation: `DPOP_MAX_CLOCK_SKEW_SECONDS = 300`, so `iat` must be within ±300 s. The server
  remembers each `jti` (the userdata contains `dpop-proof-*` replay markers), so **every request
  needs a fresh proof**, including retries.
- `htu` scheme and host: the host runs behind cloudflared and honors `X-Forwarded-Proto`
  (`apps/server/src/requestUrl.ts`). Always sign `https://<tunnel host><path>`, even for the
  WebSocket.

### 1.6 Relay DPoP token exchange

`POST https://relay.t3.codes/v1/client/dpop-token`
(`packages/contracts/src/relay.ts` `RelayExchangeDpopAccessTokenEndpoint`;
client `packages/client-runtime/src/relay/managedRelay.ts`).

Headers:

- `content-type: application/x-www-form-urlencoded`
- `dpop: <proof>`, with `htm=POST`, `htu=https://relay.t3.codes/v1/client/dpop-token` and no `ath`

Body (form):

```
grant_type=urn:ietf:params:oauth:grant-type:token-exchange
subject_token=<Clerk t3-relay JWT>
subject_token_type=urn:ietf:params:oauth:token-type:jwt
requested_token_type=urn:ietf:params:oauth:token-type:access_token
resource=https://relay.t3.codes
scope=environment:connect environment:status
client_id=t3-web
```

Response: `{"access_token","issued_token_type":"urn:ietf:params:oauth:token-type:access_token","token_type":"DPoP","expires_in":1800,"scope":"environment:connect environment:status"}`.
The official client rejects the response unless the granted `scope` equals the requested scope.

Allowed `client_id` and scope pairs (`infra/relay/src/auth/RelayTokens.ts`):

- `t3-web` may have `environment:connect` and `environment:status`.
- `t3-mobile` may additionally have `mobile:registration` (needed for `/v1/mobile/agent-activity`).

TTL: "30 minutes". Cache per (account `sub`, client_id, relay URL, key thumbprint, scopes), and
refresh 5 s before expiry. On `RelayAuthInvalidError` with `reason: "invalid_bearer"`, discard the
cached token and retry once.

### 1.7 Relay error shape

These are tagged JSON bodies (Effect `Schema.TaggedError`). Examples:

```json
{"_tag":"RelayAuthInvalidError","code":"auth_invalid","reason":"missing_bearer|invalid_bearer|invalid_dpop|not_authorized","dpopFailureReason":"...","traceId":"..."}   // 401
```

Others are `RelayEnvironmentConnectNotAuthorizedError` (403), `RelayEnvironmentEndpointUnavailableError`
(502), `RelayEnvironmentEndpointTimedOutError` (504) and `RelayInternalError` (500).

### 1.8 Environment bootstrap exchange (host `/oauth/token`)

Source: `packages/client-runtime/src/authorization/remote.ts` `exchangeRemoteDpopAccessToken`;
server `apps/server/src/auth/EnvironmentAuth.ts`.

`POST {httpBaseUrl}/oauth/token`

Headers:

- `content-type: application/x-www-form-urlencoded`
- `dpop: <proof>`, with `htm=POST`, `htu=https://<host>/oauth/token` and no `ath`

Body:

```
grant_type=urn:ietf:params:oauth:grant-type:token-exchange
subject_token=<credential from relay connect>
subject_token_type=urn:t3:params:oauth:token-type:environment-bootstrap
requested_token_type=urn:ietf:params:oauth:token-type:access_token
client_label=<free text, e.g. "Discord Presence">      (optional)
client_device_type=desktop|mobile|tablet|bot|unknown    (optional)
client_os=<e.g. "Linux">                                (optional)
scope=<space-separated subset>                          (optional; omit to get the credential's scopes)
```

Response: `{"access_token","issued_token_type","token_type":"DPoP","expires_in":<s>,"scope":"..."}`.
Compute `expiresAtMs = now + expires_in*1000`.

The credential gets the standard client scopes (`AuthStandardClientScopes`) and the session
subject `cloud-connect`. For read-only presence you only need **`orchestration:read`**
(`apps/server/src/auth/RpcAuthorization.ts`). Requesting `scope=orchestration:read` should narrow
the session (open question O6).

`docs/internals/06_t3-connect.md`: "Connect sessions never renew on the host. They last an hour
and every new one is minted through the relay."

### 1.9 Optional device approval

If the host setting `requireConnectDeviceApproval` is true (default **false**,
`packages/contracts/src/settings.ts:1485`), relay connect or host `/oauth/token` returns **403**
`{"_tag":"EnvironmentConnectApprovalPendingError","code":"connect_approval_pending",...}`. The
user must approve the device on the host. The official client shows a verification code built
from the key thumbprint (`connectDeviceVerificationCode`): take the first 8 thumbprint characters,
find each one's index in the base64url alphabet
`A-Za-z0-9-_`, take that index mod 32 as a position in `23456789ABCDEFGHJKLMNPQRSTUVWXYZ`, and
format the result as `XXXX-XXXX` (`packages/contracts/src/auth.ts:343`). Retry
connect after approval. With approval enabled the credential lives 10 min instead of 2.

---

## 2. Discovery

### 2.1 List environments (relay)

`GET https://relay.t3.codes/v1/environments` with `authorization: Bearer <Clerk JWT or CLI OAuth token>`.

```json
{"environments":[{"environmentId":"...","label":"My Desktop",
  "endpoint":{"httpBaseUrl":"https://<tunnel-host>/","wsBaseUrl":"wss://<tunnel-host>/","providerKind":"cloudflare_tunnel"},
  "linkedAt":"2026-...Z"}]}
```

`providerKind` is one of `manual`, `cloudflare_tunnel` or `t3_relay` (`RelayManagedEndpoint` in
`packages/contracts/src/relay.ts`). `GET /v2/client/devices` (Bearer) lists registered
client devices; you do not need it.

### 2.2 Environment status (relay, optional)

`POST https://relay.t3.codes/v1/environments/{environmentId}/status` with no body and these headers:

- `authorization: DPoP <relay token>`
- `dpop: <proof with ath, htm=POST, htu=.../status>`

The token needs scope `environment:status`. The response is:

```json
{"environmentId","endpoint":{...},"status":"online|offline","checkedAt":"...",
 "descriptor":{...ExecutionEnvironmentDescriptor}?, "error"?, "endpointFailure"?, "endpointStatus"?,
 "offlineReason":"tunnel_released"?, "traceId"?}
```

This is a cheap way to show "machine offline" in presence without opening a socket.

### 2.3 Connect (relay mints a bootstrap credential)

`POST https://relay.t3.codes/v1/environments/{environmentId}/connect`

Headers:

- `authorization: DPoP <relay token>`
- `dpop: <proof, ath = sha256(relay token)>`
- `content-type: application/json`

The token needs scope `environment:connect`. Body:

```json
{"clientKeyThumbprint":"<your JWK thumbprint>","deviceId":"<optional stable id>"}
```

`clientProofKeyThumbprint` is the new name and `clientKeyThumbprint` is a "deprecated alias". The
official client still sends `clientKeyThumbprint`. Either way, the value **must equal** the
thumbprint of the key that signs the `dpop` header.

Response: `{"environmentId","endpoint":{httpBaseUrl,wsBaseUrl,providerKind},"credential":"<opaque>","expiresAt":"<ISO>"}`.
Use the credential immediately; it lasts about 2 min.

### 2.4 Environment descriptor (host, unauthenticated)

`GET {httpBaseUrl}/.well-known/t3/environment` returns `ExecutionEnvironmentDescriptor`
(`packages/contracts/src/environment.ts`):

```json
{"environmentId","label","platform":{"os","arch","machine"?},"serverVersion",
 "orchestrationProtocolVersion":2,"databaseMigration"?,"alwaysOn"?,
 "capabilities":{"wsAckWindow"?, "shellThreadFamilies"?, "shellOlderSettled"?, "mcpHostedApproval"?, ...}}
```

Check that `environmentId` matches what you connected to, as `service.ts` does.

### 2.5 Relay metadata (public, verified unauthenticated)

- `GET /health` returns `{"ok":true,"service":"relay"}`.
- `GET /.well-known/oauth-authorization-server` reports:
  - `issuer: "https://relay.t3.codes"`
  - `token_endpoint: "https://relay.t3.codes/v1/client/dpop-token"`
  - grant type token-exchange
  - `dpop_signing_alg_values_supported: ["ES256"]`
  - scopes `environment:connect`, `environment:status` and `mobile:registration`
- `GET /.well-known/oauth-protected-resource` is also available.

---

## 3. Transport

### 3.1 WebSocket ticket

`POST {httpBaseUrl}/api/auth/websocket-ticket/rpc` with an empty body and these headers:

- `authorization: DPoP <environment access token>`
- `dpop: <proof: htm=POST, htu=https://<host>/api/auth/websocket-ticket/rpc, ath=sha256(env token)>`

The response is `{"ticket":"<opaque>","expiresAt":"<ISO>"}`. Tickets last 5 min and are single-use.

If the server answers **404**, it predates ticket audiences. Retry `POST /api/auth/websocket-ticket`
with a **new** proof whose `htu` names that path (`issueWebSocketTicketWithFallback` in
`remote.ts`).

### 3.2 Socket URL

Build the URL from `wsBaseUrl`. If its path is empty or `/`, set it to `/ws` (`rpcSocketUrl` in
`remote.ts`). Then add these query parameters:

| Param | Required | Value |
|---|---|---|
| `orchestrationProtocol` | **yes** | `2`. Without it, the upgrade returns **426** `{"code":"orchestration_protocol_incompatible"}` (`apps/server/src/ws.ts` `hasCompatibleOrchestrationProtocol`; `packages/client-runtime/src/connection/compatibility.ts`) |
| `wsTicket` | yes | ticket from 3.1 |
| `dpop` | yes (DPoP ticket) | proof `{"htm":"GET","htu":"https://<host>/ws","ath":b64url(sha256(ticket))}` |
| `frameParts` | no | `1` lets the server split frames larger than 48 KiB (section 3.5). Omit it for simplicity. |
| `ackWindow` | no | `1` to `4`; the server defaults to 1 and caps at 4 (`parseSocketAckWindow`) |
| `clientCapabilities` | no | e.g. `settingsSecretReferences,httpUsageLimitSources`; omit |
| `clientSurface` | no | `web`, `desktop`, `mobile` or `cli` |
| `clientAppVersion`, `clientDeviceType` (`desktop`, `phone`, `tablet` or `unknown`), `clientOs`, `connectionMethod=relay`, `clientOwner`, `clientDevice` | no | analytics and presentation only |

Note that `htu` is `https://`, not `wss://`, because the server reconstructs the URL from
`X-Forwarded-Proto: https` and strips the query.

Example:

```
wss://<tunnel-host>/ws?orchestrationProtocol=2&wsTicket=<t>&dpop=<proof>&clientSurface=desktop&connectionMethod=relay
```

Server path: `/ws` route in `apps/server/src/ws.ts`, then
`authenticateWebSocketUpgrade(request, "rpc")` in `apps/server/src/auth/EnvironmentAuth.ts`. A
DPoP-bound ticket requires the proof (header `dpop` or query `dpop`) with
`expectedAccessToken = ticket`. Without `wsTicket`, the server falls back to normal request auth
(`authenticateRequest`). A native client could therefore send `authorization: DPoP <token>` and a
`dpop` header on the upgrade itself; this is untested (open question O2). Use the ticket.

No `Origin` or `User-Agent` checks were found on `/ws` or on the relay.

### 3.3 Frames, keepalive and timeouts

- Text frames, one JSON object per frame (`RpcSerialization.layerJson`). The decoder also accepts
  a JSON array (a batch).
- Client keepalive: the official client sends `{"_tag":"Ping"}` after 5 s with nothing received,
  and treats 15 s without any inbound frame as dead (`packages/client-runtime/src/rpc/session.ts`).
- Server keepalive: the server sends `{"_tag":"Pong"}` after 20 s idle
  (`apps/server/src/socketHeartbeat.ts`). Answer every `Ping` you receive with a `Pong`; this
  costs nothing.
- Socket open timeout: 15 s in the official client.

### 3.4 Session lifetime

The environment access token lasts about 1 h. When it expires or is revoked, the server **closes
the socket** (`ws.ts`, `SessionStore`).

The official client renews 60 s early (`DPOP_ACCESS_TOKEN_REFRESH_SKEW_MS = 60_000`,
`renewDpopBeforeExpiry` in `service.ts`). It runs relay connect, then host `/oauth/token` again
**with the same key**. The server's `SessionStore.awaitInvalidation` then moves the open socket to
the new session, provided the successor has the same proof key, the same subject and a superset of
the scopes. The socket stays open.

The simpler alternative for a presence client is to reconnect from section 2.3 when the socket
closes, then resume the shell stream with `afterSequence`.

### 3.5 Frame splitting (only if `frameParts=1`)

`packages/shared/src/socketFrameParts.ts`: frames larger than 48 KiB are split. Every part except
the last starts with `\u001e` (ASCII RS). Strip the prefix and concatenate until a frame arrives
without it.

---

## 4. Application wire protocol (Effect RPC 4.2 over JSON)

Source: `effect/src/unstable/rpc/RpcMessage.ts`, `RpcClient.ts` and `RpcServer.ts`; method tags
from `packages/contracts/src/rpc.ts` and `packages/contracts/src/orchestrationV2.ts`.

### 4.1 Envelope

Client to server:

```json
{"_tag":"Request","id":0,"tag":"server.getConfig","payload":{},"headers":[]}
{"_tag":"Ack","requestId":1}
{"_tag":"Interrupt","requestId":1}
{"_tag":"Ping"}
{"_tag":"Eof"}
```

- `id` is a JSON **number** or string. Effect's schema is
  `RequestIdSchema = Schema.Union([Schema.String, Schema.Number])` (`RpcMessage.ts:454`). The JS
  client uses a plain number counter, `let requestIdCounter = 0` (`RpcClient.ts:208`), which is
  module-global, so official ids do not restart at 0 per socket. Use any unique number per socket.
  The server echoes the id as `requestId` with the same type.
- `headers` is an array of `[name, value]` pairs; `[]` is fine.
- `traceId`, `spanId` and `sampled` are optional; omit them.

Server to client:

```json
{"_tag":"Chunk","requestId":1,"values":[ <item>, <item> ]}
{"_tag":"Exit","requestId":0,"exit":{"_tag":"Success","value": <result>}}
{"_tag":"Exit","requestId":1,"exit":{"_tag":"Failure","cause":[{"_tag":"Fail","error":{"_tag":"EnvironmentAuthorizationError",...}}]}}
{"_tag":"Defect","defect": ...}
{"_tag":"Pong"}
{"_tag":"ClientProtocolError", ...}
```

- A non-streaming RPC replies with a single `Exit`.
- A streaming RPC replies with `Chunk`s and finally an `Exit`.
- **Backpressure:** after each `Chunk`, send `{"_tag":"Ack","requestId":<same id>}`. If you forget,
  the stream stalls after `ackWindow` chunks (default 1).
- Failure `cause` entries are `Fail` (a typed error), `Die` (a defect) or `Interrupt`.

### 4.2 Methods a presence client needs

All of these need scope `orchestration:read`.

| Tag | Kind | Payload | Result |
|---|---|---|---|
| `server.getConfig` | unary | `{}` | `ServerConfig` |
| `server.probe` | unary | `{}` | `{"serverTime"?}` (liveness check) |
| `subscribeServerConfig` | stream | `{}` (many optional flags, e.g. `omitKeybindings:true`) | first item `{"version":1,"type":"snapshot","config":{...}}`, then updates |
| `orchestration.subscribeShell` | stream | see 4.3 | `OrchestrationV2ShellStreamItem` |
| `orchestration.subscribeThread` | stream | `{"threadId","afterSequence"?,"requestCompletionMarker"?}` | `snapshot`, `event`, text deltas and `synchronized` |
| `orchestration.getThreadProjection` | unary | `{threadId,...}` | full thread projection (turns, token usage) |
| `orchestration.getThreadFamily` | unary | `{threadId}` | `{snapshotSequence, threads[]}`, including subagents |
| `orchestration.getThreadTitles` | unary | `{"threadIds":[...]}` | `{threadId: title}` |
| `server.getUsageSummary` | unary | see `rpc.ts` | usage totals |

**Do not call** `orchestration.dispatchCommand`, `launchThread`, `stopWorkflow` or any other
mutating method.

`ServerConfig` (`server.getConfig`) contains these fields relevant to presence:

- `environment` (the descriptor)
- `cwd` and `hostname?`
- `providers[]`: each `{instanceId, driver, displayName?, models:[{slug, name, shortName?,...}], ...}`.
  Use it to turn `thread.modelSelection.{instanceId, model}` into a display name.

### 4.3 `orchestration.subscribeShell`

Input (`OrchestrationV2SubscribeShellInput`). Every field is optional:

```json
{"requestCompletionMarker": true}
```

| Field | Meaning |
|---|---|
| `afterSequence` | resume after this cursor (reconnect) |
| `httpSnapshotFallback: true` | when the server cannot replay a gap, reply `snapshot-required` instead of resending a snapshot over the socket |
| `knownProjectIdentities` | resume optimization; omit |
| `requestCompletionMarker` | send `{"kind":"synchronized"}` once the initial snapshot and replay are done |
| `omitIdleSubagents` | leave idle subagents out; only if `capabilities.shellThreadFamilies` |
| `omitOlderSettled` | leave older settled threads out and count them in `olderSettled`; only if `capabilities.shellOlderSettled` |
| `compactShell`, `compactIds` | compact wire encoding (stripped defaults, interned ids). **Avoid** unless you implement the decoder. |
| `acceptShellDeltas` | allow `cursor` heartbeats and sparse `thread.patched`. **Avoid** for simplicity; without it you get whole `thread.updated` rows. |

Recommended payload for presence: `{"requestCompletionMarker":true,"omitOlderSettled":true}`.
Include `omitOlderSettled` only when the descriptor advertises `shellOlderSettled`.

Stream items (`OrchestrationV2ShellStreamItemBase`, `orchestrationV2.ts:2922`), discriminated by
`kind`:

```text
{"kind":"snapshot","snapshot":{"schemaVersion","snapshotSequence","threads":[ThreadShell],"archivedThreads":[ThreadShell],"projects":[ProjectShell],"olderSettled"?},"resolvedRepositoryIdentityRoots"?:[..]}
{"kind":"synchronized","throughSequence"?:n}
{"kind":"snapshot-required"}
{"kind":"cursor","sequence":n}                         (only with acceptShellDeltas)
{"kind":"project.updated","sequence":n,"project":ProjectShell}
{"kind":"project.removed","sequence":n,"projectId":"..."}
{"kind":"thread.updated","sequence":n,"location":"active"|"archive","thread":ThreadShell}
{"kind":"thread.patched","sequence":n,"location":..,"threadId":..,"patch":{..}}   (only with acceptShellDeltas)
{"kind":"thread.removed","sequence":n,"location":..,"threadId":".."}
```

Rules:

- A `snapshot` **without** `resolvedRepositoryIdentityRoots` is authoritative: replace all state.
  A snapshot **with** it is a partial enrichment that carries projects only (threads empty), so
  merge it. See `packages/client-runtime/src/state/shell.ts:638`
  (`authoritative = item.resolvedRepositoryIdentityRoots === undefined`) and
  `apps/server/src/orchestration-v2/ShellStream.ts:764`.
- Track the highest `sequence` (or `snapshotSequence`) seen. Send it as `afterSequence` on
  resubscribe.
- `thread.updated` with `location: "archive"` means the thread moved to the archive. Remove it
  from the active set.

### 4.4 Key shapes

`OrchestrationProjectShell`: `{id, title, workspaceRoot, repositoryIdentity?, defaultModelSelection, createdAt, updatedAt, ...}`.

`OrchestrationV2ThreadShell` (`orchestrationV2.ts`). These fields matter for presence:

| Field | Type and notes |
|---|---|
| `id`, `projectId`, `title` | strings |
| `modelSelection` | `{instanceId, model, options?}`; `model` is the model slug (legacy rows also carry `provider`) |
| `providerInstanceId` | provider instance, e.g. a Codex or Claude instance |
| `runtimeMode`, `interactionMode`, `branch`, `worktreePath` | context |
| `lineage` | `{parentThreadId, relationshipToParent: "fork"\|"subagent"\|null, rootThreadId, sideChat?, workflowStep?}` |
| `status` | `"idle"` or a RunStatus: `preparing`, `queued`, `starting`, `running`, `waiting`, `completed`, `interrupted`, `failed`, `cancelled` or `rolled_back` |
| `activityRunStatus` | `preparing`, `starting`, `running`, `waiting` or null (status of the live run) |
| `activeRunId`, `activityRunStartedAt` | live run id and start time ("working for N min") |
| `latestRunId`, `latestRunRequestedAt`, `latestRunStartedAt`, `latestRunCompletedAt` | ISO timestamps |
| `latestRunStopRequested`, `latestRunBackgroundWake` | booleans |
| `pendingRuntimeRequest` | null or `{id, kind, createdAt, blocking?, userOnly?}`; kind is one of `command`, `file-read`, `file-change`, `mcp-elicitation`, `permission`, `dynamic_tool_call`, `user_input` or `auth_refresh` |
| `pendingBackgroundTasks[]` | `{kind: "command"\|"monitor"\|"subagent"\|"background_task", taskId, awaited?, needsUserAction?, needsUserActionAt?, ...}` |
| `runningSubagentCount` | number |
| `lastError`, `lastErrorClass`, `lastErrorCode`, `usageLimitResetAt` | failure details |
| `latestVisibleMessage` | `{id, role, text, updatedAt}`; avoid showing message text on Discord |
| `createdAt`, `updatedAt`, `archivedAt`, `settledAt`, `settledOverride`, `pinnedAt`, `deletedAt`, `delegatedFrom` | lifecycle |

Token usage is **not** in the shell. It lives in the thread projection:
`providerTurns[].tokenUsage {usedTokens, maxTokens?, inputTokens?, cachedInputTokens?, outputTokens?, reasoningOutputTokens?, updatedAt}`
plus `model?`. Get it with `orchestration.getThreadProjection` or `subscribeThread`.

### 4.5 HTTP alternatives (no WebSocket)

The same environment DPoP token works on these routes. Each request needs `authorization: DPoP`,
a fresh `dpop` proof with `ath`, and the header **`x-t3-orchestration-protocol: 2`**:

- `GET {httpBaseUrl}/api/orchestration/shell?omitOlderSettled=true` returns
  `OrchestrationV2ShellHttpSnapshot`, the same snapshot shape plus a cursor.
  - With `resumeFrom=<seq>` it may return `{"resumable":true}`.
  - The proof's `htu` excludes the query.
- `GET {httpBaseUrl}/api/orchestration/threads/{threadId}` (also `/bounded`, `/transcript` and
  `/history`)
- `GET {httpBaseUrl}/api/projects`
- `GET {httpBaseUrl}/api/auth/session`

Polling `/api/orchestration/shell` every 15 to 30 s is a valid fallback if WebSocket support is a
problem.

---

## 5. Deriving "current activity" per thread

Reimplement `projectThreadAwarenessV2` from `packages/shared/src/agentAwareness.ts`, together with
its helpers in `packages/shared/src/orchestrationV2PendingBackgroundWork.ts`. This is exactly the
logic the mobile app and relay use for "Agent is working" cards.

```
fn phase(t) -> Option<Phase>:
  if !listed(t.lineage): return None          // listed = relationshipToParent != "subagent" && !sideChat && !workflowStep
  p = match:
    t.pendingRuntimeRequest?.kind == "user_input"                         -> WaitingForInput
    t.pendingRuntimeRequest != null && kind != "auth_refresh"             -> WaitingForApproval
    any(t.pendingBackgroundTasks, needsUserAction == true)                -> WaitingForInput
    (subagent request from a child; see below)                            -> WaitingForInput/Approval
    switch (t.activityRunStatus ?? t.status):
      "preparing" | "starting"  -> Starting
      "running"   | "waiting"   -> Running
      "completed" -> if holdsCompletion(tasks) || monitorWake(t) { Running } else { Completed }
      "failed"    -> Failed
      "idle"|"queued"|"interrupted"|"cancelled"|"rolled_back" -> None
  if p == Completed && t.latestRunStopRequested == true: None
  if t.delegatedFrom != null && p in {Completed, Failed}: None
  run = t.activityRunStatus ?? t.status
  if t.settledOverride == "settled"
     && (p in {Completed, Failed} || (p == Running && run == "completed"))
     && !holdsCompletion(tasks): None
  return p

holdsCompletion(tasks) = any(task.awaited == true || task.kind in {"subagent","background_task"})
monitorWake(t)         = t.latestRunBackgroundWake == true
                         && any(task.kind == "monitor" && !task.taskId.starts_with("pull-request-watch:"))
```

Headlines (`headlineForPhase`):

| Phase | Headline | Detail |
|---|---|---|
| starting | "Starting agent" | |
| running | "Agent is working" | |
| waiting_for_approval | "Approval needed" | |
| waiting_for_input | "Waiting for input" | |
| completed | "Agent finished" | "Review the completed task." |
| failed | "Agent failed" | "The agent run failed." |
| stale | "Update delayed" | relay-side only (`infra/relay/src/agentActivity/agentActivityAggregate.ts`) |

Other values:

- `modelTitle = thread.modelSelection.model`, the slug. Map it to a display name through
  `ServerConfig.providers[].models[]`, matching `instanceId` to the provider and `slug` to the
  model.
- `projectTitle = projects[thread.projectId].title`.
- `updatedAt = thread.updatedAt`.

Subagent waits: a parent can show "waiting" because a **child** (subagent or side chat) waits on
the user (`subagentUserWait`). The shell omits idle subagents only when you ask it to, so with
default flags the shell includes subagent threads. For each subagent thread `c` with
`c.lineage.relationshipToParent == "subagent"`:

- If `c.pendingRuntimeRequest` is non-null, its kind is not `auth_refresh`, the request is either
  not `user_input` or has `userOnly == true`, and `c.activityRunStatus != null`, then the parent
  identified by `c.lineage.parentThreadId` gets WaitingForInput when the kind is `user_input`, and
  WaitingForApproval otherwise.
- Any background task with `needsUserAction == true` gives the parent WaitingForInput.

The exact parent-propagation code lives in the client state layer
(`packages/client-runtime/src/state/*`; grep for `pendingSubagentRequest`). This refinement is
optional for presence.

Presence policy suggestions (not from source):

- Choose a "focused" thread. Prefer the most recent `updatedAt` among threads whose phase is
  `running`, `starting` or `waiting_*`; otherwise use the most recent `completed`.
- Use `activityRunStartedAt` (or `latestRunStartedAt`) as Discord's `timestamps.start`.
- Show the count of active threads (phase not null and not completed or failed) in the party size.
- Do not publish `latestVisibleMessage.text`, `branch` or `workspaceRoot` without opt-in: they can
  leak private information.

### 5.1 Relay-side aggregate (mobile only)

`GET https://relay.t3.codes/v1/mobile/agent-activity` with `authorization: DPoP` and a proof with
`ath`. It needs a relay token with scope `mobile:registration`, which only `client_id=t3-mobile`
can get. The response:

```json
{"aggregate": null | {"title","subtitle","activeCount","updatedAt",
  "activities":[{"environmentId","threadId","projectTitle","threadTitle","modelTitle","phase","status","updatedAt","deepLink"}]}}
```

This would give cross-machine presence with **no socket**. But it presents as the mobile app, and
it is probably populated only while a mobile device or live activity is registered (open question
O4). Treat it as an experimental shortcut, not the main path.

---

## 6. Versioning and compatibility

- `ORCHESTRATION_PROTOCOL_VERSION = 2` (`packages/contracts/src/environment.ts`).
  - Send `orchestrationProtocol=2` on `/ws` and `x-t3-orchestration-protocol: 2` on orchestration
    HTTP routes.
  - A mismatch returns 426 `orchestration_protocol_incompatible`.
  - `descriptor.orchestrationProtocolVersion` missing means v1; such a host is too old, so tell
    the user to update.
- Read `descriptor.serverVersion`, and use `descriptor.capabilities.*` to gate optional flags
  (`wsAckWindow`, `shellThreadFamilies`, `shellOlderSettled`).
- Ticket audiences: `/api/auth/websocket-ticket/rpc` may 404 on old hosts; fall back to the bare
  path.
- Schemas evolve by adding optional fields. Decode with `#[serde(default)]` and ignore unknown
  fields. Model `kind` and `_tag` enums with a catch-all `Unknown` variant. The thread stream
  already defines `OrchestrationV2UnknownThreadStreamEvent` for forward compatibility.
- Clerk: pin `__clerk_api_version=2026-11-18`, the value the shipped desktop sends.
- The relay API is versioned in its path (`/v1/...`, `/v2/client/devices`).

---

## 7. Open questions (verify before relying on them)

| # | Question | How to verify |
|---|---|---|
| O1 | Clerk Native email-code sign-in works from a non-SDK client with `_is_native=1`, and what is the `t3-relay` JWT lifetime? | Do a sign-in against your own account and decode the `exp` claim of the minted JWT locally (do not log the JWT). |
| O2 | Does the `/ws` upgrade accept header-based `authorization: DPoP` and `dpop` without a ticket? | Try it once; on 401, use the ticket path. |
| O3 | Does the host require low-S ECDSA signatures? | Use the `p256` crate, which normalizes, and skip the question. |
| O4 | Is `/v1/mobile/agent-activity` non-null for an account with no registered mobile device, and is a third party presenting as `t3-mobile` acceptable? | Call it once with a `t3-mobile` token. Prefer the WS path regardless. |
| O5 | Is using `client_id=t3-web` from a native third-party client acceptable to the T3 maintainers? | Ask upstream. No user-agent or origin checks were found. |
| O6 | Does `scope=orchestration:read` at host `/oauth/token` narrow the session as expected and leave `subscribeShell` working? | Request it and check the returned `scope`, then subscribe. |
| O7 | Without `acceptShellDeltas`, are all updates full `thread.updated` rows? | Read `ShellStream.ts` around delta emission, or observe the stream. |
| O9 | Is the tunnel hostname zone stable (always under a T3-owned domain)? | Inspect `endpoint.httpBaseUrl` from `/v1/environments`. Never hardcode it. |
| O11 | Does session migration (renew before expiry) work for a third-party client, or is reconnecting simpler? | Reconnecting is fine for presence. |

---

## 8. Rust implementation guide (ordered calls)

Suggested crates: `reqwest` (rustls), `tokio-tungstenite`, `p256` with `ecdsa` and `jwk`, `sha2`,
`base64` (URL_SAFE_NO_PAD), `uuid`, `serde_json`, `keyring`.

**One-time setup**

1. Generate a P-256 key and store it in the keyring. Compute the JWK `x` and `y` and
   `thumbprint = b64url(sha256({"crv","kty","x","y"}))`.
2. Clerk Native sign-in (section 1.3):
   1. `POST https://clerk.t3.codes/v1/client?_is_native=1&__clerk_api_version=2026-11-18`.
      Save the `Authorization` response header as `client_jwt`.
   2. `POST /v1/client/sign_ins` with `identifier=<email>`.
   3. `POST .../prepare_first_factor` with `strategy=email_code&email_address_id=..`.
   4. `POST .../attempt_first_factor` with `strategy=email_code&code=..`. Save
      `created_session_id`.
   5. Store `client_jwt` and `session_id`, and always replace `client_jwt` with any newer
      `Authorization` response header.

**Each connect cycle**

3. Mint a Clerk JWT:
   `POST https://clerk.t3.codes/v1/client/sessions/{sid}/tokens/t3-relay?_is_native=1`
   with `Authorization: <client_jwt>`. Read `.jwt`.
4. `GET https://relay.t3.codes/v1/environments` with `authorization: Bearer <jwt>`. Pick
   environments, saving `environmentId`, `endpoint.httpBaseUrl` and `endpoint.wsBaseUrl`.
5. `POST https://relay.t3.codes/v1/client/dpop-token` (form) with:
   - a `dpop` proof (POST, `htu` = that URL, no `ath`)
   - `grant_type=urn:ietf:params:oauth:grant-type:token-exchange`
   - `subject_token=<fresh jwt>` and `subject_token_type=urn:ietf:params:oauth:token-type:jwt`
   - `requested_token_type=urn:ietf:params:oauth:token-type:access_token`
   - `resource=https://relay.t3.codes`
   - `scope=environment:connect environment:status` and `client_id=t3-web`

   This gives `relay_at` (30 min). Cache it.
6. Optional: `POST https://relay.t3.codes/v1/environments/{id}/status` with
   `authorization: DPoP relay_at` and a `dpop` proof with `ath`. If the status is `offline`,
   show "offline" and stop here.
7. `POST https://relay.t3.codes/v1/environments/{id}/connect` with:
   - `authorization: DPoP relay_at`
   - a `dpop` proof with `ath`
   - JSON body `{"clientKeyThumbprint":"<thumbprint>"}`

   This gives `credential` and `endpoint`. Handle 403 `connect_approval_pending` (section 1.9).
8. `GET {httpBaseUrl}/.well-known/t3/environment`. Check `environmentId` and
   `orchestrationProtocolVersion == 2`, and read `capabilities`.
9. `POST {httpBaseUrl}/oauth/token` (form) with:
   - a `dpop` proof (POST, `https://<host>/oauth/token`, no `ath`)
   - `grant_type=urn:ietf:params:oauth:grant-type:token-exchange`
   - `subject_token=<credential>`
   - `subject_token_type=urn:t3:params:oauth:token-type:environment-bootstrap`
   - `requested_token_type=urn:ietf:params:oauth:token-type:access_token`
   - `client_label=Discord Presence`, `client_device_type=desktop`, `client_os=Linux`
   - optionally `scope=orchestration:read`

   This gives `env_at` and `expires_in`.
10. `POST {httpBaseUrl}/api/auth/websocket-ticket/rpc` with `authorization: DPoP env_at` and a
    `dpop` proof (POST, `ath = sha256(env_at)`). This gives `ticket`. On 404, retry on
    `/api/auth/websocket-ticket` with a new proof.
11. Build the proof `{"htm":"GET","htu":"https://<host>/ws","jti","iat","ath":sha256(ticket)}`.
    Connect to
    `wss://<host>/ws?orchestrationProtocol=2&wsTicket=<ticket>&dpop=<proof>&clientSurface=desktop&clientDeviceType=desktop&connectionMethod=relay`,
    percent-encoding the values.
12. Send `{"_tag":"Request","id":0,"tag":"server.getConfig","payload":{},"headers":[]}`, then
    wait for `Exit` with `requestId` `0`. Cache `providers[].models[]` for display names.
13. Send `{"_tag":"Request","id":1,"tag":"orchestration.subscribeShell","payload":{"requestCompletionMarker":true},"headers":[]}`.
    - For each `{"_tag":"Chunk","requestId":1,"values":[...]}`, apply each item (section 4.3),
      then reply `{"_tag":"Ack","requestId":1}`.
    - After `{"kind":"synchronized"}`, state is current, so recompute presence.
    - Recompute on every later `thread.*` or `project.*` item, debounced to at most 1 Discord
      update per 15 s (Discord's rate limit).
14. Keepalive: if nothing arrives for 5 s, send `{"_tag":"Ping"}`. If nothing arrives for 15 s,
    treat the socket as dead. Answer any `Ping` with `{"_tag":"Pong"}`.
15. Expiry and disconnect: about 60 s before `env_at` expires, or when the socket closes, redo
    steps 3 to 11 (reusing `relay_at` while it is valid). Resubscribe with
    `{"afterSequence":<last seq>,"requestCompletionMarker":true}`. If you get
    `snapshot-required`, or the `Exit` is a failure, resubscribe without `afterSequence`.
16. For each listed thread, compute the phase with section 5 and publish the focused thread to
    Discord. The fields available are:
    - project title, thread title and model name
    - phase headline
    - `activityRunStartedAt` as the start timestamp
    - the count of active threads

Every DPoP proof gets a new `jti` (UUID v4) and the current `iat`. Never reuse a proof, not even
on a retry.
