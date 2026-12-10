# api-man

A desktop API client that keeps your requests as plain YAML files in a folder you own.

It does what you use Postman for, with no account, no sync, and no cloud. Import your Postman
collections, and export back when you need to hand something to a teammate who hasn't switched.
It is a single native binary written in Rust, with the UI in [egui](https://github.com/emilk/egui).

## Why files

Every request is one YAML file in a directory tree. `git diff` shows what changed in a request,
code review works on API changes, and merging two people's work is a normal merge, not a sync
conflict.

```
my-api/
  collection.yaml          name, shared variables, headers, auth, scripts
  collection.local.yaml    git-ignored: values of secret collection variables
  users/
    folder.yaml            optional: folder auth, scripts, docs
    list-users.yaml
    create-user.yaml
  environments/
    dev.yaml               committed: variable names, non-secret values
    dev.local.yaml         git-ignored: the secrets
  .gitignore               created for you, excludes the *.local.yaml files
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
scripts:
  post: |
    pm.test("first user has an id", function () {
      pm.expect(pm.response.json().users[0].id).to.be.ok
    })
    pm.environment.set("firstUserId", pm.response.json().users[0].id)
asserts:
  - res.code === 200
  - res.json().users.length === 2
```

Key/value blocks accept a compact map (as above), or a list when you need to disable a row, mark
it secret, or attach a file. Files are written back in whichever form loses nothing, so diffs stay
small. The format is the same one the earlier Electron version wrote, so existing collections open
unchanged.

## What it does

- **Requests**: every standard method; query params; headers; JSON, text, XML, multipart form
  (with file uploads), URL-encoded, GraphQL, and binary bodies; bearer, basic, and API-key auth.
  A query string typed into the URL moves into the Params table. Pasting a `curl` command into the
  URL bar imports it.
- **Auth inheritance**: a request or folder set to *Inherit* uses the nearest folder's auth, then
  the collection's. The Auth tab says where it comes from.
- **Variables**: `{{name}}` works everywhere, coloured by state as you type (defined, missing, or
  generated), with a hover card showing the value and where it came from. Precedence is
  collection, then environment, then session. Postman's dynamic variables (`{{$guid}}`,
  `{{$timestamp}}`, `{{$randomEmail}}`, and the rest) are generated on each send. A strip under
  the URL bar lists any variable the request uses that isn't defined.
- **Environments**: switch from the top bar. Mark a value secret with the lock and it is written
  only to the git-ignored `*.local.yaml`, so a team can share an environment's shape without its
  credentials. Collection variables work the same way, through `collection.local.yaml`. An
  environment's two files are paired by file name, so renaming it inside the file keeps its
  secrets, and an imported environment that shares a name with yours comes in as
  "Name (imported)" rather than mixing with it.
- **Scripting**: pre-request and post-response JavaScript at collection, folder, and request
  level, run outermost first. Postman's `pm.*` API is implemented, so scripts pasted from Postman
  run unchanged: `pm.test`, `pm.expect` (chai-style), `pm.response.*`, `pm.environment` /
  `pm.collectionVariables` / `pm.variables`, `pm.request` (headers, URL and query, method, raw
  body), `pm.sendRequest`,
  `pm.execution.setNextRequest` / `skipRequest`, and a CryptoJS subset for request signing.
  The Scripts tab has insertable snippets for common tasks. Variables set by scripts live for the
  session only, so a token from a login response never lands in a committed file. Each
  environment keeps its own, so switching from Staging to Production doesn't carry a token over; a variable a
  script unsets stays unset for the session, until set again or brought back in *Session
  variables*. `setTimeout` and `setInterval` wait in real time, and cancelling a send stops its
  scripts and any `pm.sendRequest` calls they were making.
- **Assertions**: the Tests tab takes one expression per line, evaluated against `res`, for the
  common "is it a 200" without script boilerplate.
- **Responses**: status, timing, size, and redirect chain; pretty-printed and highlighted JSON,
  XML, and HTML; images shown inline; headers, cookies, test results, script console, and exactly
  what was sent (copyable as cURL). `Ctrl+F` finds text in the body, ignoring case: every match
  is marked, and `Enter` / `Shift+Enter` step through them. Large and single-line bodies degrade
  gracefully instead of freezing the window.
- **Cookies**: a session cookie jar like a browser's, with a manager to inspect and delete them.
- **Collection runner**: run a folder or the whole collection, with iterations, a delay, and
  stop-on-failure. Requests share one variable scope, so a login request can hand a token to
  everything after it, and scripts can jump with `setNextRequest`. Each result row keeps the
  status, timing, tests, and console, not the body, so a long run stays light; the latest full
  response of each request opens in its tab.
- **Code generation**: cURL, JavaScript `fetch`, Python `requests`, HTTPie, and wget.
- **Postman import and export**: reads v2.0 and v2.1 collections and environments, writes v2.1.
- **Live reload**: edits from your editor, a `git pull`, or a branch switch appear without a
  manual refresh. Unsaved edits in open tabs are kept.
- **Auto-save**: request edits are written a second after you stop typing, and closing a tab,
  switching collections, or quitting saves what is left. A new name renames the file once you've
  finished typing it. Turn it off in Settings to save with `Ctrl+S` instead; then closing or
  leaving with unsaved edits asks first. A save that fails is reported, retried, and keeps the
  request marked unsaved.
- **Interface**: tabs with unsaved markers, a command palette (`Ctrl+K`) to jump to any request or
  action, drag a request onto a folder to move it, right-click menus, side-by-side or stacked
  panes, and light and dark themes that follow the system by default. Open tabs come back when you
  reopen a collection.

### Postman compatibility

Import converts folders, requests, scripts, auth, bodies, and variables. Anything that can't be
carried across is listed after the import rather than dropped silently. File-upload fields are the
main case, since the files themselves aren't in the export: choose them again with the file
button.

Export writes a v2.1 collection Postman accepts. Two things are reshaped on the way out because
v2.1 has nowhere to put them: collection-level headers are folded into each request, and
declarative `asserts:` become an equivalent `pm.test` script.

## Running it

Needs Rust 1.95 or newer (egui's minimum).

```bash
cargo run --release -p api-man      # build and start the app
cargo build --release -p api-man    # binary at target/release/api-man
```

On Linux the native file dialogs use the XDG desktop portal, which most desktops provide.

### macOS app

Double-clicking the bare binary opens it in Terminal. To get an app that opens from Finder,
Launchpad, Spotlight, and the Dock, build the bundle:

```bash
scripts/macos-app.sh --install      # builds api-man.app and copies it to /Applications
scripts/macos-app.sh                # or just build target/release/api-man.app
scripts/macos-app.sh --universal    # one app for both Apple silicon and Intel Macs
```

It uses Rust, Apple's command line tools, and macOS's built-in Perl to read Cargo's build output.
Custom Cargo target directories and target architectures are respected; the bundle is placed
beside the executable (or in `<target-dir>/universal/release` with `--universal`). Installation
verifies a staged copy and keeps the previous app available for rollback until replacement succeeds.
The app is signed ad hoc, which is enough on the Mac that built it. Copied to another
Mac, Gatekeeper blocks the first launch: right-click it and choose *Open*, or run
`xattr -dr com.apple.quarantine /Applications/api-man.app`.

### Tests

```bash
cargo test --workspace
```

This runs the core library's tests (YAML round-trips, request building, the HTTP engine against a
local server, scripting, Postman import/export, code generation) and the app's tests:

- **End-to-end** (`crates/app/src/e2e.rs`): drives the app's actions against a real HTTP server on
  localhost: create, edit, save, send, a script setting a token, a second request using it through
  bearer auth, rename-on-save, a two-iteration run, cancel, delete, live reload, and tab restore.
- **Interaction** (`crates/app/src/interaction.rs`): clicks and types through the real widget
  tree, found by accessibility role and label: opening from the sidebar, the Send button and
  `Ctrl+Enter`, editing the URL, params, method, and body type, `Ctrl+S`, the command palette,
  dialogs, the environment menu, and delete from the context menu.
- **Render** (`crates/app/src/screenshots.rs`): draws every screen, tab, and dialog offscreen
  through wgpu, in both themes, to catch panics and layout loops. Set
  `APIMAN_SCREENSHOTS=<dir>` to save each screen as a PNG.

### Keyboard

`Ctrl` is `Cmd` on macOS.

| | |
|---|---|
| `Ctrl+K` | Command palette: jump to a request or run any command |
| `Ctrl+Enter` | Send the request |
| `Ctrl+S` / `Ctrl+Shift+S` | Save / save all |
| `Ctrl+N` | New request next to the current one |
| `Ctrl+W` | Close the tab |
| `Ctrl+L` | Focus the URL |
| `Ctrl+F` | Find in the response body (`Enter` / `Shift+Enter`: next / previous, `Esc`: close) |
| `Ctrl+E` | Environments |
| `Ctrl+Shift+C` | Generate code for the request |
| `Ctrl+Shift+Enter` | Run the collection |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous tab |
| `Ctrl+O` | Open a collection |
| `Ctrl+I` | Import a Postman collection |
| `Ctrl+,` | Settings |
| `F1` | All shortcuts |

## Layout

```
crates/
  core/                  apiman-core: everything except the UI
    src/
      model.rs           requests, folders, collections, environments, results
      template.rs        {{variable}} resolution and dynamic values
      store/             YAML <-> model, the directory tree on disk
      http/
        build.rs         request -> what goes on the wire (pure, no network)
        engine.rs        reqwest, redirects, timeouts, TLS, decompression, cookies
        runner.rs        scripts -> build -> send -> scripts -> asserts; collection runs
      scripting/         QuickJS sandbox and the pm.* API
      postman/           v2.x import and export
      codegen.rs         snippets and cURL parsing
      state.rs           recent collections and settings (~/.config/api-man)
      watcher.rs         live reload
  app/                   api-man: the egui desktop app
    src/
      app.rs             app state and every action that changes it
      theme.rs           colours, fonts, sizes: the only place they're defined
      widgets.rs         buttons, tabs, fields, and other hand-drawn controls
      code_editor.rs     highlighting editor with line numbers
      ui/                the screens: top bar, sidebar, request, response, runner, dialogs
```

The split is deliberate: anything that decides *what* to send is pure and unit-tested; anything
that touches a socket or the filesystem is isolated behind it. The UI never blocks: requests and
runs execute on a background Tokio runtime and report back over a channel.

Per-machine preferences (theme, split direction, open tabs) are stored by the app, never in a
collection, so they can't end up in a commit.

## Security notes

- Scripts run in an embedded QuickJS interpreter with no filesystem, process, or network access
  beyond `pm.sendRequest`, and a time limit: 5 s of running, plus up to 60 s waiting on timers.
  A script stuck inside a built-in the interpreter can't interrupt (`join` on a huge array-like)
  is abandoned after 7 s; it may keep a CPU core busy until api-man restarts, and quitting
  doesn't wait for it. Console output keeps 5,000 lines or 1 MB per script. That is a guardrail against mistakes, not a security
  boundary: as with Postman or Bruno, you're running code you or your team wrote. Read the
  scripts in a third-party collection before running it.
- Secrets marked in an environment or the collection are written only to the `*.local.yaml`
  files, owner-only, which the generated `.gitignore` excludes. If git would commit one anyway
  (it was tracked before, or a later `.gitignore` rule un-ignores it), the app says so. Exports
  leave secret values blank. Auth values typed directly into a request or the collection land
  in committed files, so point those at a variable instead.
- A collection can't reach outside its folder through links: a linked `environments` folder
  isn't read or written, and the tree and live reload don't follow links.
- Uploads (file fields and binary bodies) come from inside the collection folder, or from a file
  you chose with a file button on this computer. A collection you were sent can't name
  `~/.ssh/id_rsa`, by path, variable, or link, and post it on Send. Settings lists and forgets
  the files you chose.
- Turning off TLS verification in Settings applies to the whole app and is flagged while off.
- `Authorization`, `Proxy-Authorization`, `Cookie`, the API-key header, and headers named like
  a credential (`X-Api-Key`, `X-Auth-Token`, ...) are dropped when a redirect leaves the
  origin: another host, another port, or https to http. A `user:password@` in the URL becomes a
  visible Basic `Authorization` header. Jar cookies follow their own domain
  rules, and a response can't set a cookie for a public suffix such as `com` or `co.uk`.

## Troubleshooting

**Large responses**: a minified page is often one enormous line, and soft-wrapping or
highlighting that is what stalls a viewer. Above 300 KB, or when a line runs past 5,000
characters, the body is shown as plain unwrapped text and the viewer says why; lines past 5,000
characters are broken up to be shown (Save keeps them whole). Bodies past 5 MB are cut off on
screen, and JSON isn't formatted if indenting would pass that; scripts and assertions still see
the full response, up to 25 MB. Images larger than the graphics card's texture limit, or 40
megapixels, aren't shown; Save keeps them.

**The tree doesn't update on `git pull`**: recursive file watching is unavailable on some
filesystems. Use *Reload from disk* in the collection menu or the sidebar's `…` menu.

## Licence

MIT. The bundled fonts, Inter and JetBrains Mono, are under the SIL Open Font License; see
`crates/app/assets/fonts/`. The icon's lightning bolt is from Phosphor Icons (MIT), and
`scripts/make-icon.py` redraws it. The bundled public suffix list
(`crates/core/assets/public_suffix_list.dat`, from publicsuffix.org) is under the Mozilla Public
License 2.0.
