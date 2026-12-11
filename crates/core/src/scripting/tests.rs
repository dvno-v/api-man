use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::model::{Body, BodyType, HttpMethod, ResponseTiming, VarMap};

fn scopes() -> VariableScopes {
    let mut collection = VarMap::new();
    collection.insert("baseUrl".into(), "https://api.test".into());
    VariableScopes { collection, ..VariableScopes::default() }
}

fn sent() -> SentRequest {
    SentRequest { method: "GET".into(), url: "https://api.test/v1".into(), ..SentRequest::default() }
}

fn response_with(status: u16, status_text: &str, body: &str) -> HttpResponse {
    HttpResponse {
        status,
        status_text: status_text.into(),
        version: "HTTP/1.1".into(),
        headers: vec![("content-type".into(), "application/json".into())],
        body: Arc::new(body.as_bytes().to_vec()),
        is_text: true,
        body_size: body.len(),
        truncated: false,
        timing: ResponseTiming { total_ms: 12.4, first_byte_ms: 8.0 },
        redirects: vec![],
    }
}

fn response() -> HttpResponse {
    response_with(200, "OK", r#"{"token":"abc","items":[1,2,3]}"#)
}

fn info() -> ScriptInfo {
    ScriptInfo { request_name: "Get user".into(), request_id: "/c/get-user.yaml".into(), iteration: 0, iteration_count: 1 }
}

fn request() -> RequestNode {
    let mut r = RequestNode::new("Get user", "/c/get-user.yaml".into());
    r.method = HttpMethod::Post;
    r.url = "{{baseUrl}}/users".into();
    r.params = vec![KeyValue::new("limit", "2")];
    r.headers = vec![KeyValue::new("Accept", "application/json"), KeyValue::new("X-Off", "1").disabled()];
    r.body = Body::text(BodyType::Json, r#"{"a":1}"#);
    r
}

fn pre(code: &str) -> ScriptOutcome {
    run_pre_request(code, &scopes(), &request(), &info(), None)
}

fn post(code: &str) -> ScriptOutcome {
    run_post_response(code, &[], &scopes(), &sent(), &response(), &info(), None)
}

fn post_with(code: &str, response: HttpResponse) -> ScriptOutcome {
    run_post_response(code, &[], &scopes(), &sent(), &response, &info(), None)
}

fn asserts(lines: &[&str]) -> ScriptOutcome {
    let lines: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
    run_post_response("", &lines, &scopes(), &sent(), &response(), &info(), None)
}

fn var(outcome: &ScriptOutcome, name: &str) -> Option<String> {
    outcome.runtime_vars.get(name).cloned().flatten()
}

fn passes(outcome: &ScriptOutcome) -> Vec<bool> {
    outcome.tests.iter().map(|t| t.passed).collect()
}

fn one_test(code: &str) -> TestResult {
    let outcome = post(&format!("pm.test('t', () => {{ {code} }})"));
    assert_eq!(outcome.error, None, "script error for {code}");
    assert_eq!(outcome.tests.len(), 1, "expected one test for {code}");
    outcome.tests[0].clone()
}

fn ok(code: &str) {
    let t = one_test(code);
    assert!(t.passed, "expected `{code}` to pass, got {:?}", t.error);
}

fn fails(code: &str) -> String {
    let t = one_test(code);
    assert!(!t.passed, "expected `{code}` to fail");
    t.error.unwrap_or_default()
}

// ---------------------------------------------------------------- expect

#[test]
fn expect_passes_and_fails_the_basics() {
    ok("pm.expect(1).to.equal(1)");
    fails("pm.expect(1).to.equal(2)");
    ok("pm.expect({ a: 1 }).to.eql({ a: 1 })");
    ok("pm.expect([1, 2]).to.include(2)");
    ok("pm.expect('abc').to.match(/b/)");
    ok("pm.expect(200).to.be.oneOf([200, 201])");
    ok("pm.expect([1, 2]).to.have.lengthOf(2)");
    ok("pm.expect({ a: 1 }).to.have.property('a', 1)");
}

#[test]
fn expect_negates_with_not() {
    ok("pm.expect(1).to.not.equal(2)");
    let error = fails("pm.expect(1).to.not.equal(1)");
    assert_eq!(error, "expected 1 not to equal 1");
}

#[test]
fn expect_explains_what_it_expected() {
    assert_eq!(fails("pm.expect(404).to.equal(200)"), "expected 404 to equal 200");
    assert_eq!(fails("pm.expect('a').to.equal('b')"), "expected \"a\" to equal \"b\"");
}

#[test]
fn expect_type_checks_work_as_chain_and_call() {
    ok("pm.expect('x').to.be.a('string')");
    ok("pm.expect([]).to.be.an('array')");
    ok("pm.expect({}).to.be.an('object')");
    ok("pm.expect(null).to.be.a('null')");
    ok("pm.expect(3).to.be.a('number').and.above(2)");
    ok("pm.expect([]).to.be.an.instanceOf(Array)");
    assert_eq!(fails("pm.expect(1).to.be.a('string')"), "expected 1 to be a string");
    assert_eq!(fails("pm.expect([]).to.be.an('object')"), "expected [] to be an object");
    ok("pm.expect(1).to.not.be.a('string')");
}

#[test]
fn expect_covers_the_chai_subset_scripts_use() {
    ok("pm.expect({ a: { b: 1 } }).to.deep.equal({ a: { b: 1 } })");
    fails("pm.expect({ a: 1 }).to.equal({ a: 1 })");
    ok("pm.expect(5).to.be.above(4).and.below(6)");
    ok("pm.expect(5).to.be.at.least(5).and.at.most(5)");
    ok("pm.expect(5).to.be.within(1, 10)");
    ok("pm.expect('hello world').to.include('world')");
    ok("pm.expect({ a: 1, b: 2 }).to.include({ a: 1 })");
    ok("pm.expect([{ id: 1 }]).to.deep.include({ id: 1 })");
    ok("pm.expect('hello').to.have.string('ell')");
    ok("pm.expect({ a: 1, b: 2 }).to.have.all.keys('a', 'b')");
    ok("pm.expect({ a: 1, b: 2 }).to.have.any.keys('a', 'z')");
    ok("pm.expect({ a: 1, b: 2 }).to.include.keys('a')");
    fails("pm.expect({ a: 1, b: 2 }).to.have.keys('a')");
    ok("pm.expect([1, 2, 3]).to.have.members([3, 2, 1])");
    ok("pm.expect([1, 2, 3]).to.include.members([2])");
    ok("pm.expect([1, 2, 3]).to.have.length(3)");
    ok("pm.expect([1, 2, 3]).to.have.length.above(2)");
    ok("pm.expect('').to.be.empty");
    ok("pm.expect({}).to.be.empty");
    ok("pm.expect([1]).to.not.be.empty");
    ok("pm.expect(1).to.exist");
    fails("pm.expect(undefined).to.exist");
    ok("pm.expect(true).to.be.true");
    ok("pm.expect(false).to.be.false");
    ok("pm.expect(null).to.be.null");
    ok("pm.expect(undefined).to.be.undefined");
    ok("pm.expect(NaN).to.be.NaN");
    ok("pm.expect('x').to.be.ok");
    ok("pm.expect({ a: { b: 2 } }).to.have.nested.property('a.b', 2)");
    ok("pm.expect(() => { throw new Error('boom') }).to.throw(/boom/)");
    ok("pm.expect(2).to.satisfy((n) => n % 2 === 0)");
    ok("pm.expect(1.001).to.be.closeTo(1, 0.01)");
}

#[test]
fn expect_is_global_too() {
    ok("expect(1).to.equal(1)");
}

// ------------------------------------------------------------ pre-request

#[test]
fn pre_sets_a_variable_the_later_build_can_see() {
    let outcome = pre(r#"pm.environment.set("token", "xyz")"#);
    assert_eq!(var(&outcome, "token").as_deref(), Some("xyz"));
    assert_eq!(outcome.error, None);
}

#[test]
fn pre_reads_existing_variables() {
    let outcome = pre(r#"console.log(pm.variables.get("baseUrl"))"#);
    assert_eq!(outcome.console[0].text, "https://api.test");
}

#[test]
fn pre_reports_a_throw_instead_of_crashing() {
    assert_eq!(pre(r#"throw new Error("nope")"#).error.as_deref(), Some("nope"));
    assert_eq!(pre(r#"throw "plain""#).error.as_deref(), Some("plain"));
}

#[test]
fn pre_reports_a_syntax_error() {
    let error = pre("let = ;").error.unwrap();
    assert!(error.starts_with("SyntaxError"), "{error}");
}

#[test]
fn pre_supports_await() {
    let outcome = pre(r#"const v = await Promise.resolve("async"); pm.environment.set("v", v)"#);
    assert_eq!(var(&outcome, "v").as_deref(), Some("async"));
}

#[test]
fn pre_has_no_access_to_require_or_process() {
    let first = pre(r#"require("node:fs")"#);
    assert_eq!(first.error.as_deref(), Some(r#"module "node:fs" is not available in api-man scripts"#));
    let second = pre(r#"pm.environment.set("p", typeof process)"#);
    assert_eq!(var(&second, "p").as_deref(), Some("undefined"));
}

#[test]
fn pre_does_nothing_for_an_empty_script() {
    let outcome = pre("   ");
    assert!(outcome.tests.is_empty());
    assert_eq!(outcome.error, None);
}

#[test]
fn get_after_set_sees_the_new_value() {
    let mut s = scopes();
    s.environment.insert("token".into(), "stale".into());
    let outcome = run_pre_request(
        r#"pm.environment.set("token", "fresh");
           console.log(pm.environment.get("token"));
           console.log(pm.variables.get("token"));"#,
        &s,
        &request(),
        &info(),
        None,
    );
    assert_eq!(outcome.console[0].text, "fresh");
    assert_eq!(outcome.console[1].text, "fresh");
}

#[test]
fn stores_read_in_scope_order() {
    let mut s = scopes();
    s.collection.insert("shared".into(), "from-collection".into());
    s.environment.insert("shared".into(), "from-env".into());
    let outcome = run_pre_request(
        r#"console.log(pm.environment.get("shared"));
           console.log(pm.collectionVariables.get("shared"));
           console.log(pm.variables.get("shared"));
           console.log(String(pm.environment.has("nope")));"#,
        &s,
        &request(),
        &info(),
        None,
    );
    let lines: Vec<&str> = outcome.console.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(lines, ["from-env", "from-collection", "from-env", "false"]);
}

#[test]
fn unset_is_reported_as_none() {
    let mut s = scopes();
    s.runtime.insert("token".into(), "abc".into());
    let outcome = run_pre_request(
        r#"pm.environment.unset("token"); console.log(String(pm.environment.get("token")))"#,
        &s,
        &request(),
        &info(),
        None,
    );
    assert_eq!(outcome.runtime_vars.get("token"), Some(&None));
    assert_eq!(outcome.console[0].text, "undefined");
}

#[test]
fn set_stringifies_values() {
    let outcome = pre(r#"pm.environment.set("n", 42); pm.globals.set("b", true)"#);
    assert_eq!(var(&outcome, "n").as_deref(), Some("42"));
    assert_eq!(var(&outcome, "b").as_deref(), Some("true"));
}

#[test]
fn replace_in_resolves_variables() {
    let outcome = pre(r#"console.log(pm.variables.replaceIn("{{baseUrl}}/x/{{missing}}"))"#);
    assert_eq!(outcome.console[0].text, "https://api.test/x/{{missing}}");
}

#[test]
fn pre_request_sees_the_stored_request_and_records_header_edits() {
    let outcome = pre(
        r#"console.log(pm.request.method);
           console.log(pm.request.url.toString());
           console.log(pm.request.headers.get("accept"));
           console.log(String(pm.request.headers.has("X-Off")));
           console.log(pm.request.body.raw);
           pm.request.headers.add({ key: "X-Signature", value: "sig" });
           pm.request.headers.upsert({ key: "Accept", value: "text/plain" });
           pm.request.headers.remove("X-Old");
           console.log(pm.request.headers.get("x-signature"));"#,
    );
    assert_eq!(outcome.error, None);
    let lines: Vec<&str> = outcome.console.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(lines, ["POST", "{{baseUrl}}/users?limit=2", "application/json", "false", r#"{"a":1}"#, "sig"]);
    assert_eq!(
        outcome.header_ops,
        vec![
            HeaderOp::Upsert { name: "X-Signature".into(), value: "sig".into() },
            HeaderOp::Upsert { name: "Accept".into(), value: "text/plain".into() },
            HeaderOp::Remove { name: "X-Old".into() },
        ]
    );
}

#[test]
fn info_describes_the_request() {
    let outcome = pre(r#"console.log(pm.info.eventName, pm.info.requestName, pm.info.iteration, pm.info.iterationCount)"#);
    assert_eq!(outcome.console[0].text, "prerequest Get user 0 1");
}

#[test]
fn execution_controls_flow() {
    let outcome = pre(r#"pm.execution.setNextRequest("Login"); pm.execution.skipRequest()"#);
    assert_eq!(outcome.next_request, Some(NextRequest::Named("Login".into())));
    assert!(outcome.skip_request);

    let stop = post("postman.setNextRequest(null)");
    assert_eq!(stop.next_request, Some(NextRequest::Stop));
    assert!(!stop.skip_request);

    assert_eq!(pre("1 + 1").next_request, None);
}

// ----------------------------------------------------------- post-response

#[test]
fn post_records_passing_and_failing_tests() {
    let code = r#"
      pm.test("status is 200", function () { pm.response.to.have.status(200) })
      pm.test("has token", function () { pm.expect(pm.response.json().token).to.equal("abc") })
      pm.test("this one fails", function () { pm.expect(1).to.equal(2) })
    "#;
    let outcome = post(code);
    assert_eq!(passes(&outcome), [true, true, false]);
    assert_eq!(outcome.tests[2].error.as_deref(), Some("expected 1 to equal 2"));
    assert_eq!(outcome.tests[0].error, None);
}

#[test]
fn post_extracts_a_value_into_a_variable() {
    let outcome = post(r#"pm.environment.set("authToken", pm.response.json().token)"#);
    assert_eq!(var(&outcome, "authToken").as_deref(), Some("abc"));
}

#[test]
fn declarative_asserts_run_against_res() {
    let outcome = asserts(&["res.code === 200", "res.json().items.length === 3", "res.code === 500"]);
    assert_eq!(passes(&outcome), [true, true, false]);
    assert_eq!(outcome.tests[2].error.as_deref(), Some("expression is falsy"));
    assert_eq!(outcome.tests[0].name, "res.code === 200");
}

#[test]
fn an_assert_that_throws_fails_with_the_reason() {
    let outcome = asserts(&["res.json().missing.deep"]);
    assert!(!outcome.tests[0].passed);
    assert!(outcome.tests[0].error.as_deref().unwrap().contains("undefined"), "{:?}", outcome.tests[0].error);
}

#[test]
fn an_assert_returning_undefined_passes_and_blank_lines_are_skipped() {
    let outcome = asserts(&["pm.expect(res.code).to.equal(200) && undefined", "  ", "void 0"]);
    assert_eq!(passes(&outcome), [true, true]);
}

#[test]
fn a_non_json_body_is_reported_clearly() {
    let outcome = post_with("pm.test('parse', () => pm.response.json())", response_with(200, "OK", "<html></html>"));
    assert!(outcome.tests[0].error.as_deref().unwrap().contains("not JSON"));
}

#[test]
fn response_headers_are_case_insensitive() {
    let outcome = post(r#"console.log(pm.response.headers.get("Content-Type")); console.log(String(pm.response.headers.has("CONTENT-TYPE")))"#);
    assert_eq!(outcome.console[0].text, "application/json");
    assert_eq!(outcome.console[1].text, "true");
}

#[test]
fn asserts_run_after_the_script_and_see_its_variables() {
    let outcome = run_post_response(
        r#"pm.environment.set("n", "3")"#,
        &[r#"pm.variables.get("n") === "3""#.to_string()],
        &scopes(),
        &sent(),
        &response(),
        &info(),
        None,
    );
    assert_eq!(passes(&outcome), [true]);
}

#[test]
fn accepts_a_postman_script_unchanged() {
    let script = r#"
      pm.test("Status code is 200", function () {
          pm.response.to.have.status(200);
      });
      var jsonData = pm.response.json();
      pm.collectionVariables.set("token", jsonData.token);
    "#;
    let outcome = post(script);
    assert_eq!(outcome.tests[0], TestResult::pass("Status code is 200"));
    assert_eq!(var(&outcome, "token").as_deref(), Some("abc"));
}

#[test]
fn response_shorthands_and_metadata() {
    let outcome = post(
        r#"console.log(res.code, pm.response.status, pm.response.responseTime, pm.response.responseSize);
           console.log(pm.request.method, pm.request.url.toString());
           console.log(req.method);"#,
    );
    let lines: Vec<&str> = outcome.console.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(lines, ["200 OK 12 31", "GET https://api.test/v1", "GET"]);
}

// ------------------------------------------------- idioms real collections use

#[test]
fn to_be_ok_passes_on_2xx_and_fails_on_500() {
    assert!(post("pm.test('ok', () => pm.response.to.be.ok)").tests[0].passed);
    let bad = post_with("pm.test('ok', () => pm.response.to.be.ok)", response_with(500, "Internal Server Error", ""));
    assert!(!bad.tests[0].passed);
}

#[test]
fn property_narrows_the_subject() {
    let body = r#"{"args":{"source":"newman-sample"}}"#;
    let good = post_with(
        "pm.test('t', () => pm.expect(pm.response.json().args).to.have.property('source').and.equal('newman-sample'))",
        response_with(200, "OK", body),
    );
    assert!(good.tests[0].passed);
    let bad = post_with(
        "pm.test('t', () => pm.expect(pm.response.json().args).to.have.property('source').and.equal('wrong'))",
        response_with(200, "OK", body),
    );
    assert!(!bad.tests[0].passed);
}

#[test]
fn runs_the_newman_sample_script_verbatim() {
    let script = [
        "pm.test('expect response be 200', function () {",
        "    pm.response.to.be.ok",
        "})",
        "pm.test('expect response json contain args', function () {",
        "    pm.expect(pm.response.json().args).to.have.property('source')",
        "      .and.equal('newman-sample-github-collection')",
        "})",
    ]
    .join("\n");
    let outcome = post_with(&script, response_with(200, "OK", r#"{"args":{"source":"newman-sample-github-collection"}}"#));
    assert_eq!(outcome.error, None);
    assert_eq!(passes(&outcome), [true, true]);
}

#[test]
fn negated_response_assertions() {
    let error = response_with(500, "Internal Server Error", "");
    assert!(post_with("pm.test('t', () => pm.response.to.not.be.ok)", error.clone()).tests[0].passed);
    assert!(!post("pm.test('t', () => pm.response.to.not.be.ok)").tests[0].passed);
    assert!(post("pm.test('t', () => pm.response.to.have.header('Content-Type', 'application/json'))").tests[0].passed);
    assert!(post("pm.test('t', () => pm.response.to.not.have.status(404))").tests[0].passed);
    assert!(post_with("pm.test('t', () => pm.response.to.be.serverError)", error).tests[0].passed);
}

#[test]
fn a_missing_status_is_reported_clearly() {
    let outcome = post("pm.test('t', () => pm.response.to.have.status(201))");
    assert_eq!(outcome.tests[0].error.as_deref(), Some("expected status 201, got 200 OK"));
}

#[test]
fn json_body_assertions() {
    ok("pm.response.to.have.jsonBody()");
    ok("pm.response.to.have.jsonBody('items')");
    ok("pm.response.to.have.jsonBody('token', 'abc')");
    ok("pm.response.to.be.json");
    fails("pm.response.to.have.jsonBody('nope')");
}

// ----------------------------------------------------------------- async

#[test]
fn async_tests_are_recorded_after_they_settle() {
    let outcome = post(
        r#"pm.test("async pass", async () => { await Promise.resolve(); pm.expect(1).to.equal(1) });
           pm.test("async fail", async () => { await null; pm.expect(1).to.equal(2) });
           pm.test("sync", () => {});"#,
    );
    assert_eq!(outcome.tests.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["async pass", "async fail", "sync"]);
    assert_eq!(passes(&outcome), [true, false, true]);
    assert_eq!(outcome.tests[1].error.as_deref(), Some("expected 1 to equal 2"));
}

#[test]
fn timers_run_after_the_body_in_delay_order() {
    let outcome = pre(
        r#"setTimeout(() => console.log("late"), 50);
           setTimeout(() => console.log("early"), 10);
           const cancelled = setTimeout(() => console.log("never"), 1);
           clearTimeout(cancelled);
           console.log("body");"#,
    );
    let lines: Vec<&str> = outcome.console.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(lines, ["body", "early", "late"]);
}

#[test]
fn an_infinite_loop_times_out() {
    let started = Instant::now();
    let outcome = pre_request_with_timeout(
        "while (true) {}",
        &scopes(),
        &request(),
        &info(),
        None,
        Duration::from_millis(150),
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    let error = outcome.error.unwrap();
    assert!(error.contains("timed out"), "{error}");
    assert!(error.contains("150 ms"), "{error}");
}

#[test]
fn an_infinite_loop_inside_a_test_times_out_too() {
    let outcome = post_response_with_timeout(
        "pm.test('spin', () => { for (;;) {} })",
        &[],
        &scopes(),
        &sent(),
        &response(),
        &info(),
        None,
        Duration::from_millis(150),
    );
    assert!(outcome.error.unwrap().contains("timed out"));
}

// ----------------------------------------------------------- sendRequest

type Seen = Arc<Mutex<Vec<SentRequest>>>;

fn fake_hook() -> (Seen, impl Fn(SentRequest) -> Result<HttpResponse, String> + Sync) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let hook = move |request: SentRequest| {
        log.lock().unwrap().push(request.clone());
        if request.url.contains("fail") {
            return Err("Connection refused by fail.test".to_string());
        }
        Ok(response_with(201, "Created", r#"{"access_token":"t0k"}"#))
    };
    (seen, hook)
}

#[test]
fn send_request_with_a_callback() {
    let (seen, hook) = fake_hook();
    let outcome = run_pre_request(
        r#"pm.sendRequest({
             url: "{{baseUrl}}/login",
             method: "post",
             header: [{ key: "Content-Type", value: "application/json" }],
             body: { mode: "raw", raw: JSON.stringify({ user: "ada" }) }
           }, function (err, res) {
             pm.environment.set("token", res.json().access_token);
             pm.test("login worked", () => pm.expect(res.code).to.equal(201));
           });"#,
        &scopes(),
        &request(),
        &info(),
        Some(&hook),
    );
    assert_eq!(outcome.error, None);
    assert_eq!(var(&outcome, "token").as_deref(), Some("t0k"));
    assert_eq!(passes(&outcome), [true]);
    let calls = seen.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "POST");
    assert_eq!(calls[0].url, "https://api.test/login");
    assert_eq!(calls[0].header("content-type"), Some("application/json"));
    assert_eq!(calls[0].body_text().as_deref(), Some(r#"{"user":"ada"}"#));
}

#[test]
fn send_request_with_await_and_errors() {
    let (seen, hook) = fake_hook();
    let outcome = run_post_response(
        r#"const res = await pm.sendRequest("https://api.test/token");
           console.log(res.status, res.headers.get("content-type"));
           try {
             await pm.sendRequest("https://fail.test/");
           } catch (err) {
             console.log("caught", err.message);
           }
           pm.sendRequest("https://fail.test/", (err, res) => console.log("cb", err.message, String(res)));"#,
        &[],
        &scopes(),
        &sent(),
        &response(),
        &info(),
        Some(&hook),
    );
    assert_eq!(outcome.error, None);
    let lines: Vec<&str> = outcome.console.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(lines, ["Created application/json", "caught Connection refused by fail.test", "cb Connection refused by fail.test null"]);
    assert_eq!(seen.lock().unwrap().len(), 3);
}

#[test]
fn send_request_without_a_hook_reports_it() {
    let outcome = pre(r#"pm.sendRequest("https://x.test", (err) => console.log(err.message))"#);
    assert_eq!(outcome.console[0].text, "pm.sendRequest is not available here");
}

#[test]
fn time_inside_send_hook_does_not_count_against_the_budget() {
    let hook = |_: SentRequest| {
        std::thread::sleep(Duration::from_millis(250));
        Ok(response())
    };
    let outcome = pre_request_with_timeout(
        r#"const r = await pm.sendRequest("https://api.test/slow"); console.log(r.code)"#,
        &scopes(),
        &request(),
        &info(),
        Some(&hook),
        Duration::from_millis(200),
    );
    assert_eq!(outcome.error, None);
    assert_eq!(outcome.console[0].text, "200");
}

// ------------------------------------------------------------------ legacy

#[test]
fn legacy_tests_object_and_globals() {
    let outcome = post(
        r#"tests["status is 200"] = responseCode.code === 200;
           tests["has token"] = JSON.parse(responseBody).token === "abc";
           tests["fails"] = false;
           postman.setEnvironmentVariable("legacy", "yes");
           console.log(responseHeaders["content-type"], responseTime, postman.getEnvironmentVariable("baseUrl"));"#,
    );
    assert_eq!(outcome.error, None);
    let names: Vec<&str> = outcome.tests.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["status is 200", "has token", "fails"]);
    assert_eq!(passes(&outcome), [true, true, false]);
    assert_eq!(var(&outcome, "legacy").as_deref(), Some("yes"));
    assert_eq!(outcome.console[0].text, "application/json 12 https://api.test");
}

#[test]
fn am_is_an_alias_for_pm() {
    let outcome = pre(r#"am.environment.set("x", "1")"#);
    assert_eq!(var(&outcome, "x").as_deref(), Some("1"));
}

// ----------------------------------------------------------------- console

#[test]
fn console_formats_values_and_levels() {
    let outcome = pre(
        r#"console.log("a", 1, undefined, null, { k: [1] });
           console.info("i"); console.debug("d"); console.warn("w"); console.error(new Error("e"));"#,
    );
    assert_eq!(outcome.console[0].text, "a 1 undefined null {\n  \"k\": [\n    1\n  ]\n}");
    let levels: Vec<LogLevel> = outcome.console.iter().map(|l| l.level).collect();
    assert_eq!(levels, [LogLevel::Log, LogLevel::Info, LogLevel::Log, LogLevel::Warn, LogLevel::Error]);
    assert_eq!(outcome.console[4].text, "Error: e");
}

// ------------------------------------------------------------------ crypto

#[test]
fn crypto_js_hmac_known_answer() {
    let outcome = pre(
        r#"const CryptoJS = require("crypto-js");
           console.log(CryptoJS.HmacSHA256("what do ya want for nothing?", "Jefe").toString());
           console.log(CryptoJS.HmacSHA256("what do ya want for nothing?", "Jefe").toString(CryptoJS.enc.Base64));"#,
    );
    assert_eq!(outcome.error, None);
    assert_eq!(outcome.console[0].text, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    assert_eq!(outcome.console[1].text, "W9zBRr9gdU5qBCQmCJV1x1oAPwidJzmDnexYuWTsOEM=");
}

#[test]
fn crypto_js_digests_and_encodings() {
    let outcome = pre(
        r#"console.log(CryptoJS.MD5("abc").toString());
           console.log(CryptoJS.SHA1("abc").toString());
           console.log(CryptoJS.SHA256("abc").toString(CryptoJS.enc.Hex));
           console.log(CryptoJS.SHA512("").toString().slice(0, 16));
           const wa = CryptoJS.enc.Utf8.parse("héllo");
           const b64 = CryptoJS.enc.Base64.stringify(wa);
           console.log(b64, CryptoJS.enc.Base64.parse(b64).toString(CryptoJS.enc.Utf8));
           console.log(CryptoJS.enc.Hex.stringify(CryptoJS.enc.Utf8.parse("hi")));
           console.log(btoa("user:pass"), atob("dXNlcjpwYXNz"));
           console.log(crypto.randomUUID().length);"#,
    );
    assert_eq!(outcome.error, None);
    let lines: Vec<&str> = outcome.console.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(
        lines,
        [
            "900150983cd24fb0d6963f7d28e17f72",
            "a9993e364706816aba3e25717850c26c9cd0d89d",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "cf83e1357eefb8bd",
            "aMOpbGxv héllo",
            "6869",
            "dXNlcjpwYXNz user:pass",
            "36",
        ]
    );
}

#[test]
fn url_polyfills_parse_and_build() {
    let outcome = pre(
        r#"const u = new URL("https://api.test:8443/v1/users?limit=2&q=a+b#top");
           console.log(u.hostname, u.port, u.pathname, u.searchParams.get("q"), u.hash);
           const p = new URLSearchParams({ a: "1 2", b: "x&y" });
           console.log(p.toString());"#,
    );
    assert_eq!(outcome.error, None);
    assert_eq!(outcome.console[0].text, "api.test 8443 /v1/users a b #top");
    assert_eq!(outcome.console[1].text, "a=1+2&b=x%26y");
}

#[test]
fn native_helpers_round_trip_hex() {
    assert_eq!(native::to_hex(&[0, 15, 255]), "000fff");
    assert_eq!(native::from_hex("000fff"), vec![0, 15, 255]);
}

#[test]
fn runaway_recursion_is_a_script_error_not_a_crash() {
    let outcome = pre("function f(n) { return f(n + 1) + 1 } f(0)");
    let error = outcome.error.unwrap();
    assert!(error.to_lowercase().contains("stack"), "{error}");
}

#[test]
fn runaway_allocation_is_a_script_error_not_a_crash() {
    let outcome = pre("const a = []; for (;;) a.push('x'.repeat(1 << 20))");
    assert!(outcome.error.is_some());
}

#[test]
fn set_timeout_waits_for_real_time() {
    let started = std::time::Instant::now();
    let outcome = pre(
        r#"const t0 = Date.now();
           await new Promise((done) => setTimeout(done, 150));
           console.log(String(Date.now() - t0 >= 140));"#,
    );
    assert_eq!(outcome.error, None);
    assert_eq!(outcome.console[0].text, "true");
    assert!(started.elapsed() >= std::time::Duration::from_millis(140));
}

#[test]
fn waiting_on_a_timer_is_not_running_time() {
    // Leave room for interpreter startup on shared CI runners. The timer
    // must still exceed the entire JavaScript execution budget.
    let outcome = pre_request_with_timeout(
        r#"await new Promise((done) => setTimeout(done, 750)); console.log("woke")"#,
        &scopes(),
        &request(),
        &info(),
        None,
        std::time::Duration::from_millis(500),
    );
    assert_eq!(outcome.error, None);
    assert_eq!(outcome.console[0].text, "woke");
}

#[test]
fn an_interval_repeats_until_cleared() {
    let outcome = pre(
        r#"let n = 0;
           await new Promise((done) => {
             const id = setInterval(() => { n += 1; if (n === 3) { clearInterval(id); done(); } }, 10);
           });
           setTimeout(() => console.log(String(n)), 40);"#,
    );
    assert_eq!(outcome.error, None);
    assert_eq!(outcome.console[0].text, "3");
}

#[test]
fn equal_delays_run_in_the_order_they_were_set() {
    let outcome = pre(r#"for (const n of ["a", "b", "c"]) setTimeout(() => console.log(n), 5)"#);
    let lines: Vec<&str> = outcome.console.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(lines, ["a", "b", "c"]);
}

/// Runs `code` on another thread, cancelling it after `after`.
fn cancelled_after(code: &'static str, after: std::time::Duration) -> (ScriptOutcome, std::time::Duration) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let flag = Arc::new(AtomicBool::new(false));
    let worker = {
        let flag = Arc::clone(&flag);
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let outcome = with_cancel(flag, || run_pre_request(code, &scopes(), &request(), &info(), None));
            (outcome, started.elapsed())
        })
    };
    std::thread::sleep(after);
    flag.store(true, Ordering::Relaxed);
    worker.join().unwrap()
}

#[test]
fn cancelling_stops_a_busy_script() {
    let (outcome, took) = cancelled_after("while (true) {}", std::time::Duration::from_millis(50));
    assert_eq!(outcome.error.as_deref(), Some("Script cancelled"));
    assert!(took < std::time::Duration::from_secs(1), "took {took:?}");
}

#[test]
fn cancelling_stops_a_timer_wait() {
    let (outcome, took) = cancelled_after(
        r#"await new Promise((done) => setTimeout(done, 3000)); console.log("ran")"#,
        std::time::Duration::from_millis(50),
    );
    assert_eq!(outcome.error.as_deref(), Some("Script cancelled"));
    assert!(outcome.console.is_empty());
    assert!(took < std::time::Duration::from_secs(1), "took {took:?}");
}

#[test]
fn an_earlier_unset_hides_the_name_from_every_scope() {
    let mut s = scopes();
    s.environment.insert("token".into(), "from-env".into());
    s.collection.insert("token".into(), "from-collection".into());
    s.apply_change("token", None);
    assert_eq!(s.get("token"), None);
    assert!(!s.flatten().contains_key("token"));
    let outcome = run_pre_request(
        r#"console.log(String(pm.environment.get("token")), String(pm.collectionVariables.get("token")), String(pm.variables.has("token")))"#,
        &s,
        &request(),
        &info(),
        None,
    );
    assert_eq!(outcome.console[0].text, "undefined undefined false");
    s.apply_change("token", Some("again"));
    assert_eq!(s.get("token"), Some("again"));
    assert!(s.hidden.is_empty());
}

/// Half a UTF-16 pair (from slicing an emoji, say) can't be UTF-8. It used
/// to fail reading the outcome back, losing every test and variable.
#[test]
fn a_lone_surrogate_costs_one_character_not_the_outcome() {
    let out = post(
        "const half = '😀'.slice(0, 1);
         pm.test('passes', () => {});
         pm.test('fails ' + half, () => { throw new Error('no ' + half); });
         pm.environment.set('kept', 'yes');
         pm.environment.set('half', 'a' + half + 'b');
         console.log('log', half, '\\udc00');",
    );
    assert!(out.error.is_none(), "{:?}", out.error);
    assert_eq!(out.tests.len(), 2);
    assert_eq!(out.tests[1].name, "fails \u{fffd}");
    assert_eq!(out.tests[1].error.as_deref(), Some("no \u{fffd}"));
    assert_eq!(var(&out, "kept").as_deref(), Some("yes"));
    assert_eq!(var(&out, "half").as_deref(), Some("a\u{fffd}b"));
    assert_eq!(out.console[0].text, "log \u{fffd} \u{fffd}");
    // Whole pairs are untouched.
    assert_eq!(var(&post("pm.environment.set('e', '😀\\ud83d\\ude00')"), "e").as_deref(), Some("😀😀"));
}

#[test]
fn a_timer_too_long_to_keep_runs_almost_at_once() {
    for delay in ["Infinity", "2 ** 31", "1e300"] {
        let out = post(&format!("setTimeout(() => pm.environment.set('ran', 'yes'), {delay})"));
        assert!(out.error.is_none(), "{delay}: {:?}", out.error);
        assert_eq!(var(&out, "ran").as_deref(), Some("yes"), "{delay}");
    }
}

#[test]
fn console_output_is_capped() {
    let started = std::time::Instant::now();
    let out = post("for (let i = 0; i < 200000; i++) console.log('line ' + i); console.log('x'.repeat(300000));");
    assert!(out.error.is_none(), "{:?}", out.error);
    assert_eq!(out.console.len(), 5001);
    assert_eq!(out.console[4999].text, "line 4999");
    assert!(out.console[5000].text.starts_with("… 195001 more console lines not kept"), "{}", out.console[5000].text);
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    let out = post("console.log('x'.repeat(300000))");
    assert!(out.console[0].text.ends_with("… (200000 more characters)"));
}

#[test]
fn only_so_many_sends_wait_at_once() {
    let hook = |_: SentRequest| -> Result<HttpResponse, String> { Ok(response()) };
    let out = run_post_response(
        "let refused = 0, sent = 0;
         for (let i = 0; i < 1500; i++) pm.sendRequest('https://x.test', (err) => { if (err) refused++; else sent++; });
         setTimeout(() => { pm.environment.set('sent', String(sent)); pm.environment.set('refused', String(refused)); }, 0);",
        &[],
        &scopes(),
        &sent(),
        &response(),
        &info(),
        Some(&hook),
    );
    assert!(out.error.is_none(), "{:?}", out.error);
    assert_eq!(var(&out, "sent").as_deref(), Some("1000"));
    assert_eq!(var(&out, "refused").as_deref(), Some("500"));
}

#[test]
fn edits_to_pm_request_come_back() {
    // request(): POST {{baseUrl}}/users with params limit=2, a JSON body.
    let untouched = pre("pm.request.url.toString(); pm.request.headers.add({ key: 'X', value: '1' })");
    assert!(untouched.request_edits.is_empty(), "{:?}", untouched.request_edits);

    let out = pre("pm.request.url.query.add({ key: 'page', value: '3' }); pm.request.url.query.remove('limit'); pm.request.method = 'put'; pm.request.body.raw = '{\"b\":2}'");
    assert_eq!(out.request_edits.url.as_deref(), Some("{{baseUrl}}/users?page=3"));
    assert_eq!(out.request_edits.method.as_deref(), Some("PUT"));
    assert_eq!(out.request_edits.body.as_deref(), Some("{\"b\":2}"));

    let out = pre("pm.request.url = 'https://other.test/x?a=1'; pm.request.body.update({ mode: 'raw', raw: { c: 3 } })");
    assert_eq!(out.request_edits.url.as_deref(), Some("https://other.test/x?a=1"));
    assert_eq!(out.request_edits.body.as_deref(), Some("{\"c\":3}"));

    let out = pre("pm.request.url.update('https://a.test/p#frag'); pm.request.addQueryParams('x=1&y'); console.log(pm.request.url.getHost(), pm.request.url.getPath(), pm.request.url.query.get('x'))");
    assert_eq!(out.request_edits.url.as_deref(), Some("https://a.test/p?x=1&y#frag"));
    assert_eq!(out.console[0].text, "a.test /p 1");
}

#[test]
fn word_array_random_is_the_size_asked_and_varies() {
    let out = pre(
        "const a = CryptoJS.lib.WordArray.random(16), b = CryptoJS.lib.WordArray.random(16);
         console.log(a.sigBytes, a.toString().length, a.toString() === b.toString(), CryptoJS.lib.WordArray.random(3).toString().length);
         try { CryptoJS.lib.WordArray.random(1e9) } catch (e) { console.log('refused') }",
    );
    assert!(out.error.is_none(), "{:?}", out.error);
    assert_eq!(out.console[0].text, "16 32 false 6");
    assert_eq!(out.console[1].text, "refused");
}
