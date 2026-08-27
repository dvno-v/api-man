# api-man

A desktop API client that keeps your requests as plain YAML files in a folder you own.

Built as an alternative to Postman: no account, no forced sync, no cloud. Import your existing
Postman collections, export back to them when you need to hand something to a teammate who hasn't
switched.

## Why files

Every request is one YAML file in a directory tree. That means `git diff` shows what changed in a
request, code review works on API changes, and merging two people's work is a normal merge instead
of a sync conflict.

```
my-api/
  collection.yaml          name, shared variables, shared headers, collection auth
  users/
    list-users.yaml
    create-user.yaml
  environments/
    dev.yaml               committed — variable names, non-secret values
    dev.local.yaml         gitignored — the actual secrets
  .gitignore               created for you, excludes *.local.yaml
```

A request file:

```yaml
name: List Users
seq: 0
method: GET
url: "{{baseUrl}}/{{apiVersion}}/users"
params:
  limit: "2"
headers:
  Accept: application/json
auth:
  type: bearer
  token: "{{token}}"
asserts:
  - res.code === 200
  - res.json().users.length === 2
scripts:
  post: |
    pm.test("first user has an id", function () {
      pm.expect(pm.response.json().users[0].id).to.be.ok
    })
    pm.environment.set("firstUserId", pm.response.json().users[0].id)
```

Key/value blocks accept a compact map (as above) or a list when you need to disable a row or mark
it secret. Files are written back in whichever form loses nothing, so diffs stay small.

## What it does

- **Requests** — all standard methods, query params, headers, JSON/text/XML/form/url-encoded
  bodies, bearer / basic / API-key auth, per-request or inherited from the collection.
- **Environments** — `{{variable}}` interpolation with collection → environment → runtime
  precedence. Secrets are split into a gitignored `*.local.yaml` so a team can share the shape of
  an environment without its credentials.
- **Scripting** — pre-request and post-response JavaScript. The `pm.*` API is implemented, so
  scripts pasted from Postman run unchanged: `pm.test`, `pm.expect`, `pm.response.json()`,
  `pm.response.to.have.status(200)`, `pm.response.to.be.ok`, `pm.environment.set(...)`.
- **Assertions** — a declarative `asserts:` list for the common case, one expression per line,
  evaluated against `res`. No script boilerplate for "is it a 200".
- **Collection runner** — run a folder or the whole collection in order, sharing one variable
  scope so a login request can hand a token to everything after it.
- **Postman import/export** — reads v2.0 and v2.1 collections and environments, writes v2.1 back.
- **Live reload** — edits from your editor, a `git pull`, or a branch switch appear without a
  manual refresh.
- **Interface** — side-by-side or stacked panes, a command palette (`Ctrl/Cmd+K`) for jumping to any
  request, right-click menus on the tree, light and dark themes following the system by default, and
  resizable panes (double-click a divider to reset).

### Postman compatibility

Import converts folders, requests, scripts, auth, bodies, and variables. Anything that cannot be
carried across is reported as a warning rather than dropped silently — file-upload body fields and
binary bodies are the main cases, since the files themselves are not in the export.

Export writes a v2.1 collection Postman accepts. Two things are reshaped on the way out because
v2.1 has nowhere to put them: collection-level headers are folded into each request, and
declarative `asserts:` become an equivalent `pm.test` script.

## Running it

```bash
npm install
npm run dev          # development, with hot reload
npm run build        # typecheck + bundle to out/
npm run dist         # package an installer into release/
```

### Tests

```bash
npm test             # unit tests (no network, no display)
npm run test:e2e     # end-to-end: launches the built app, drives the real UI
npm run test:all     # both, with a build in between
```

The end-to-end test starts a stub API and a throwaway collection, launches the packaged app, and
drives it over the DevTools protocol — opening a request, sending it, and checking the response,
the assertions, what actually went on the wire, and a folder run. It needs a display. Set
`APIMAN_E2E_SHOTS=<dir>` to keep a screenshot of each step.

### Keyboard

| | |
|---|---|
| `Ctrl/Cmd+K` | Command palette — jump to a request or run an action |
| `Ctrl/Cmd+Enter` | Send the current request |
| `Ctrl/Cmd+S` | Save |
| `Ctrl/Cmd+N` | New request |
| `Ctrl/Cmd+O` | Open a collection |
| `Ctrl/Cmd+I` | Import a Postman collection |

## Interface notes

Colours, radii, and sizes are defined once as custom properties at the top of
`renderer/src/styles.css`. Light is declared on bare `:root` so it is always complete; dark is a
token swap applied either by `prefers-color-scheme` or by an explicit `data-theme` on the root
element. Nothing below that block hard-codes a colour, so retheming means editing two blocks.

Pane sizes, split direction, and the theme choice live in `localStorage`, deliberately: they are
per-machine preferences, not part of the collection, and should never end up in a commit.

Icons are inline SVG in `components/Icon.tsx` rather than a font or a package — an icon font falls
back to whatever the system has, which is how the theme button once rendered a stray arrow.

## Layout

```
src/
  main/                  Electron main process — everything privileged
    http/
      build.ts           request → what goes on the wire (pure, no network)
      engine.ts          undici, redirects, timeouts, TLS
      runner.ts          build → pre-script → send → post-script → asserts
    store/
      schema.ts          YAML ↔ model (pure)
      fs-store.ts        the directory tree on disk
      write-tree.ts      materialise a collection as files
    postman/             v2.x import and export
    scripting/           node:vm sandbox and the assertion helper
    ipc.ts               every renderer call, one channel, always a Result
  preload/               the only surface the renderer can reach
  renderer/              React UI
  shared/                types, the IPC contract, variable interpolation
```

The split is deliberate: anything that decides *what* to send is pure and unit-tested;
anything that touches a socket or the filesystem is isolated behind it.

## Security notes

- The renderer runs with `contextIsolation` on and no Node access. It renders response bodies from
  arbitrary servers, so it is treated as untrusted.
- Scripts run in a `node:vm` context with no `require`, `process`, or filesystem. That is a
  guardrail against mistakes, **not a sandbox** — `vm` is escapable. The trust model is the same as
  Postman's or Bruno's: you are running code you or your team wrote. Read the scripts in a
  third-party collection before running it, as you would any other code.
- Secrets marked in an environment are written only to `*.local.yaml`, which the generated
  `.gitignore` excludes. Auth values typed directly into a request or the collection land in
  committed files — point those at a variable instead.
- Turning off TLS validation in settings is per-app and shows a warning while it is off.

## Troubleshooting

**`Electron failed to install correctly`** — npm 12 blocks postinstall scripts by default, so
Electron never downloads its binary. Allow it:

```bash
npm install-scripts approve electron esbuild
node node_modules/electron/install.js
```

**Large responses** — a minified page is often one enormous line, and soft-wrapping or
syntax-highlighting that is what makes an editor stall. Above ~300 KB, or when a line runs past
5,000 characters, the body is shown as plain unwrapped text and the viewer says why. Bodies past
5 MB are truncated on screen; the full response is still what assertions and scripts see.

**Compressed responses** — `gzip`, `deflate`, and `br` are decoded before anything else sees the
body. `undici.request` hands back the raw wire bytes, unlike `fetch`, so this is done explicitly in
`engine.ts`. Reported size is the decoded size.

**Note on dialogs** — Electron does not implement `window.prompt` (it throws) and `window.confirm`
blocks the renderer on a native dialog, so naming and delete confirmations use an in-app dialog
instead. If you add a new one, use `askText` / `askConfirm` from the store rather than the
`window.*` equivalents.

**The collection tree doesn't update on `git pull`** — recursive file watching is unavailable on
some filesystems. Use the Refresh button in the sidebar footer.
