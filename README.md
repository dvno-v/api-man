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
  collection.local.yaml    git-ignored, encrypted collection secrets
  users/
    folder.yaml            optional: folder auth, scripts, docs
    list-users.yaml
    create-user.yaml
  environments/
    dev.yaml               committed: variable names, non-secret values
    dev.local.yaml         git-ignored, encrypted environment secrets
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
small. Shared YAML remains readable by earlier versions. See [the upgrade instructions](#security-and-upgrading-to-03) before saving local secrets with version 0.3.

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
  only to the encrypted, git-ignored `*.local.yaml`, so a team can share an environment's shape without its
  credentials. Collection variables work the same way, through `collection.local.yaml`. An
  environment's two files are paired by file name, so renaming it inside the file keeps its
  secrets, and an imported environment that shares a name with yours comes in as
  "Name (imported)" rather than mixing with it.
- **Scripting**: pre-request and post-response JavaScript at collection, folder, and request
  level, run outermost first after local approval. Supported Postman APIs include `pm.test`, `pm.expect` (chai-style), `pm.response.*`, `pm.environment` /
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
  XML, and HTML; images shown inline; headers, cookies, test results, script console, and a masked
  request preview (copyable as cURL). Body and Headers show the values the API returned,
  including tokens. Copy body and Save keep those values intact.
  `Ctrl+F` finds text in the body, ignoring case: every match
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
cargo build --release --locked -p api-man    # binary at target/release/api-man
```

On Linux the native file dialogs use the XDG desktop portal, which most desktops provide.
Use `sh scripts/linux-release.sh` for a native Linux archive and SHA-256 checksum beside
the release binary. The packaging script needs Python 3 and GNU tar. Build on a compatible
Linux distribution for the glibc version you intend to support.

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
The script signs local builds ad hoc. Public macOS distribution requires a separate
Developer ID signing and notarization step.

### Tests

```bash
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo audit --deny yanked --deny unsound  # requires cargo-audit
# Run in a disposable OS account with an unlocked credential service
cargo test --workspace --locked --test native_vault -- --ignored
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
that touches a socket or the filesystem is isolated behind it. Requests and
runs execute on a background Tokio runtime and report back over a channel.

Per-machine preferences (theme, split direction, open tabs) are stored by the app, never in a
collection, so they can't end up in a commit.

## Security and upgrading to 0.3

Open **Security** with the lock on the top bar or from the environment menu.
The settings apply to the current collection and environment on this computer.
The selection with no environment has its own settings.

1. **Keep secrets local.** Pasted cURL and Postman imports turn recognized credentials
   into secret variables. The same check runs before saving requests. It covers bearer
   tokens, Basic passwords, API keys, URL userinfo, authorization and cookie headers,
   and common sensitive names in query parameters, form fields and JSON string values.
   Use the lock in Environments or Collection settings for custom names. Shared YAML
   and Postman exports carry blank secret variables and references.
2. **Migrate existing secrets.** Choose **Encrypt existing local files** in Security to
   upgrade the collection's legacy plaintext `*.local.yaml` and `*.local.yml` files.
   Saving an edited environment or collection also encrypts its local file. Existing shared
   YAML is unchanged until saved. Inspect older files, exports and Git history for literals.
   Rotate any credentials that were exposed. Encryption cannot revoke an old token.
3. **Check the request URL.** You can send requests to any HTTP or HTTPS destination.
   The app ignores destination lists saved by earlier versions. Check URLs, inherited
   auth and upload paths before running a shared collection. Use HTTPS for real secrets.
4. **Review scripts.** Restricted mode blocks a send or run that would execute unapproved
   JavaScript, including assertions. Inspect the collection, enclosing folders and requests
   before trusting the current version. Separately enable access to secrets and unmasked
   responses or extra HTTP calls through `pm.sendRequest`. To store a login token from
   `pm.response.json()`, enable **Allow scripts to read secrets and unmasked responses**.
   You can view and copy the token yourself without granting script access.
   A change to executable code, including a Git reload or an unsaved edit, invalidates the
   approval. A running sequence uses the snapshot taken at its start.
   Session variables that contain recognized login tokens stay masked when a script
   copies them to another name. Sessions follow the environment file, so a new file
   with the same display name cannot inherit the previous session.
5. **Protect production.** Activate the environment and select **Protected environment**.
   Look for the red **PROTECTED** badge. POST, PUT, PATCH, DELETE, scripted requests and
   all folder and collection runs require confirmation. If the reviewed request or environment
   changes during confirmation, review the new prompt. A server may still change state on GET.
   Use separate, least-privilege credentials for production.

### Storage and recovery

The app encrypts local secret files using AES-256-GCM. The OS stores the key for each file
in macOS Keychain, Windows Credential Manager or Linux Secret Service. On Linux, start and
unlock a Secret Service provider such as GNOME Keyring. Secure saves fail visibly if the
keyring is unavailable. Unlock it and retry, restarting the app if necessary. Keep the
original window open until unsaved edits are secure.

Keys are tied to the local file's absolute location and OS account. Use the app to rename
environments. Before moving a collection or changing computers, make sure you can restore
the secrets from a separate password manager. Restore the original path to recover files
moved by mistake. Older versions cannot read encrypted files. Keep them out of Git even
when encrypted. Without the key, a ciphertext backup alone cannot restore those values.

TLS verification starts enabled. TLS exceptions, file selections and cookie jars are scoped
to each collection and environment. Previous global TLS exceptions and upload grants are
discarded. Cookies are kept in memory. Use Settings to clear them or revoke file selections.
Uploads can read regular files inside the collection or files you selected. Local secret
files are excluded. Review file paths before sending an unfamiliar request.

### What the controls cover

The Sent pane, generated code, copied snippets, logs and test output mask recognized
credentials or known secret values. Snippets skip upload files and the Sent pane hides
upload bodies. Replace placeholders before using a snippet.

The response body and headers can contain tokens, cookies and credentials echoed by the
server. Check them before sharing your screen, clipboard or saved response files.
Detection is heuristic. Arbitrary literals in scripts, documentation, custom
formats, transformed secrets and binary data may escape recognition. Review diffs and
exports before sharing them. Avoid embedding secrets in scripts or request descriptions.

QuickJS limits memory and running time. A script gets 5 seconds of execution and up to
60 seconds of timer waits. An uninterruptible built-in can leave a worker busy until restart.
Console output is limited to 5,000 lines or 1 MB per script. Approved scripts can edit
requests, inspect responses and change session variables. Grant permissions only to code
you trust. Local encryption cannot protect against a compromised OS account.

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
