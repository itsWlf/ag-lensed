// Answers API requests with the routes of lensed_session::api, for the tests that compare them with serve.py (host/py/tests/test_native_routes.py).
// Usage: routes <root> <project>, then one JSON request per line on stdin: {method, target, headers, body (base64), python}.
// Each answer is one JSON line: {status, contentType, body (base64)}, or {python: reason} for a request that goes to the sidecar.
// With --dump <file.exr> it prints the headers of an EXR as the exr crate reads them.

use std::io::{BufRead, Write};

use base64::Engine;
use lensed_session::api::{Api, Outcome, Request};
use serde_json::{json, Value};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() == 2 && args[0] == "--dump" {
        match exr::meta::MetaData::read_from_file(&args[1], false) {
            Ok(meta) => println!("{:#?}", meta.headers),
            Err(e) => println!("error: {e}"),
        }
        return;
    }
    if args.len() != 2 {
        eprintln!("usage: routes <root> <project>");
        std::process::exit(2);
    }
    let api = Api::new(args[0].clone().into(), Some(args[1].clone().into()));
    let b64 = base64::engine::general_purpose::STANDARD;
    let stdout = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Err(e) => json!({ "status": 400, "contentType": "text/plain", "body": b64.encode(e.to_string()) }),
            Ok(v) => {
                let mut request = Request::new(v["method"].as_str().unwrap_or("GET"), v["target"].as_str().unwrap_or(""));
                if let Some(headers) = v["headers"].as_object() {
                    request.headers = headers.iter().map(|(k, v)| (k.to_lowercase(), v.as_str().unwrap_or("").to_string())).collect();
                }
                request.body = b64.decode(v["body"].as_str().unwrap_or("")).unwrap_or_default();
                request.python = v["python"].as_bool().unwrap_or(true);
                match api.handle(&request) {
                    Outcome::Done(r) => json!({ "status": r.status, "contentType": r.content_type, "body": b64.encode(&r.body) }),
                    Outcome::Python(reason) => json!({ "python": reason }),
                }
            }
        };
        let mut out = stdout.lock();
        let _ = writeln!(out, "{answer}");
        let _ = out.flush();
    }
}
