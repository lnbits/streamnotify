use lnbits::extension::host as h;
use serde_json::{Value as V, json};
wit_bindgen::generate!({path:"wasm/streamnotify.wit",world:"streamnotify", generate_all});
type Res<T = V> = Result<T, &'static str>;
const APP: &str = "streamnotify";
const E: &str = "entries";
const O: &str = "orders";
fn id() -> String {
    h::random_id(&h::RandomIdRequest { prefix: "r".into() }).id
}
fn now() -> u64 {
    h::now().timestamp
}
fn text<'a>(v: &'a V, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("").trim()
}
fn field<'a>(v: &'a V, k: &str) -> Res<&'a str> {
    let t = text(v, k);
    if t.is_empty() || t.len() > 2000 {
        return Err("Missing or invalid field");
    }
    Ok(t)
}
fn num(v: &V, k: &str) -> u64 {
    v[k].as_u64()
        .or_else(|| text(v, k).parse().ok())
        .unwrap_or_default()
}
fn bounded(v: &V, k: &str, max: u64) -> Res<u64> {
    let n = num(v, k);
    if n == 0 || n > max {
        Err("Amount out of range")
    } else {
        Ok(n)
    }
}
fn tx<T>(f: impl FnOnce(&str) -> Res<T>) -> Res<T> {
    let t = h::storage_start_transaction();
    match f(&t.tx_id) {
        Ok(x) if h::storage_commit_transaction(&t).ok => Ok(x),
        Ok(_) => Err("Commit uncertain"),
        Err(e) => {
            h::storage_rollback_transaction(&t);
            Err(e)
        }
    }
}
fn decode(row: &V) -> Res {
    serde_json::from_str(text(row, "data_json")).map_err(|_| "Invalid record")
}
fn get(table: &str, key: &str, t: Option<&str>) -> Res {
    if key.is_empty() || key.len() > 128 {
        return Err("Invalid ID");
    }
    let r = h::storage_get(&h::StorageGetRequest {
        table: table.into(),
        id: key.into(),
        tx_id: t.map(Into::into),
    });
    decode(&serde_json::from_str(&r.data_json.ok_or("Not found")?).map_err(|_| "Invalid row")?)
}
fn put(table: &str, v: &V, t: Option<&str>) -> Res<()> {
    let mut row = json!({"id":field(v,"id")?,"wallet":text(v,"wallet"),"parent":text(v,"parent"),"provider":text(v,"provider"),"data_json":v.to_string()});
    if table == O {
        row["attempt"] = v["attempt"].clone();
        row["state"] = v["status"].clone();
    }
    if !h::storage_set(&h::StorageSetRequest {
        table: table.into(),
        data_json: row.to_string(),
        tx_id: t.map(Into::into),
    })
    .ok
    {
        return Err("Storage failed");
    }
    Ok(())
}
fn change(table: &str, key: &str, f: impl FnOnce(&mut V) -> Res<()>) -> Res {
    tx(|t| {
        let mut v = get(table, key, Some(t))?;
        f(&mut v)?;
        put(table, &v, Some(t))?;
        Ok(v)
    })
}
fn rows(table: &str, filter: V, offset: u32) -> Res<Vec<V>> {
    let r = h::storage_get_paginated(&h::StoragePaginatedRequest {
        table: table.into(),
        filters_json: filter.to_string(),
        search: String::new(),
        search_fields: vec![],
        sort_by: "id".into(),
        descending: false,
        limit: 25,
        offset,
        tx_id: None,
    });
    let page: Vec<V> = serde_json::from_str(&r.rows_json).map_err(|_| "Invalid list")?;
    page.iter().map(decode).collect()
}
fn wallet_list() -> Vec<V> {
    h::list_user_wallets(&h::WalletsRequest { wallet_type: None })
        .wallets
        .into_iter()
        .map(|w| json!({"id":w.id,"name":w.name,"type":w.wallet_type,"ready":w.receiving_ready}))
        .collect()
}
fn owner_view(mut v: V) -> V {
    for k in [
        "secret",
        "access",
        "refresh",
        "clientSecret",
        "oauth",
        "k1",
        "k2",
        "privateKey",
        "password",
        "token",
        "otp",
        "challenge",
        "statusToken",
        "exchanging",
        "attempt",
        "account",
        "pr",
    ] {
        v.as_object_mut().unwrap().remove(k);
    }
    v
}
fn account_changed(e: &V, o: &V) -> bool {
    e["account"] != o["account"] || e["channel"] != o["channel"]
}
fn dashboard(v: V) -> Res {
    let offset = num(&v, "offset").min(1_000_000) as u32;
    let entries = rows(E, json!({}), offset)?;
    let mut orders = rows(O, json!({}), offset)?;
    for o in &mut orders {
        if retryable(o) {
            let service = entries.iter().find(|e| e["id"] == o["parent"]);
            let missing;
            let e = if let Some(e) = service {
                e
            } else {
                missing = get(E, field(o, "parent")?, None)?;
                &missing
            };
            o["canRetry"] = json!(e["active"] == true && e["connected"] == true);
            if account_changed(e, o) {
                o["reviewAccount"] = e["account"].clone();
                o["reviewChannel"] = e["channel"].clone();
            }
        }
    }
    let entries: Vec<_> = entries.into_iter().map(owner_view).collect();
    let orders: Vec<_> = orders.into_iter().map(owner_view).collect();
    Ok(json!({"entries":entries,"orders":orders,"wallets":wallet_list()}))
}
fn manage(v: V) -> Res {
    if matches!(text(&v, "action"), "create" | "edit")
        && (field(&v, "title")?.len() > 140
            || text(&v, "description").len() > 2000
            || text(&v, "channel").len() > 64)
    {
        return Err("Check title, description and channel lengths");
    }
    if v["action"] == "create" || (v["action"] == "edit" && !text(&v, "clientSecret").is_empty()) {
        let cur = field(&v, "currency")?.to_uppercase();
        if cur.len() != 3
            || !cur.bytes().all(|c| c.is_ascii_uppercase())
            || !lnbits::extension::utils_currencies::list_currencies()
                .currencies
                .contains(&cur)
        {
            return Err("Unsupported currency");
        }
    }

    match text(&v, "action") {
        "create" => {
            let origin = field(&v, "origin")?;
            let url = url::Url::parse(origin).map_err(|_| "Invalid origin")?;
            if url.origin().ascii_serialization() != origin
                || !(url.scheme() == "https"
                    || url.scheme() == "http"
                        && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
            {
                return Err("Use the LNbits HTTPS origin");
            }
            let wallet = text(&v, "wallet");
            let wallets = wallet_list();
            let selected = wallets
                .iter()
                .find(|w| w["id"] == wallet)
                .ok_or("Select an owned wallet")?;
            if !matches!(text(selected, "type"), "lightning" | "onchain")
                || selected["ready"] != true
            {
                return Err("Select an owned wallet");
            }
            let mut e = json!({"id":id(),"origin":origin,"title":field(&v,"title")?,"description":text(&v,"description"),"wallet":wallet,"active":true,"created":now()});
            if selected["type"] == "onchain" {
                e["provider"] = json!("onchain");
            }
            let chain = text(&v, "chain");
            if !chain.is_empty() {
                if e["provider"] == "onchain"
                    || !wallets
                        .iter()
                        .any(|w| w["id"] == chain && w["type"] == "onchain" && w["ready"] == true)
                {
                    return Err("Choose a ready on-chain wallet alongside a Lightning wallet");
                }
                e["chain"] = json!(chain);
            }
            configure(&mut e, &v)?;
            if !chain.is_empty() || selected["type"] == "onchain" {
                ensure_schedule()?;
            }
            put(E, &e, None)?;
            Ok(owner_view(e))
        }
        "edit" => Ok(owner_view(change(E, field(&v, "id")?, |e| {
            if e["archived"] == true {
                return Err("Archived service");
            }
            e["title"] = json!(field(&v, "title")?);
            e["description"] = json!(text(&v, "description"));
            if !text(&v, "channel").is_empty() {
                e["channel"] = json!(field(&v, "channel")?);
                e["amount"] = json!(bounded(&v, "amount", 100000000)?);
            }
            if !text(&v, "clientSecret").is_empty() {
                configure(e, &v)?;
                for key in [
                    "access",
                    "refresh",
                    "oauth",
                    "exchanging",
                    "account",
                    "until",
                    "expires",
                    "connected",
                ] {
                    e[key] = V::Null;
                }
            }
            Ok(())
        })?)),
        "toggle" => Ok(owner_view(change(E, field(&v, "id")?, |e| {
            if e["archived"] == true {
                return Err("Archived service");
            }
            e["active"] = json!(e["active"] != true);
            Ok(())
        })?)),
        _ => admin(v),
    }
}
fn active(key: &str) -> Res {
    let e = get(E, key, None)?;
    if e["active"] != true {
        return Err("Disabled");
    }
    Ok(e)
}
fn public(e: &V) -> V {
    let mut out = json!({});
    for k in ["title", "description", "amount", "currency", "channel"] {
        if !e[k].is_null() {
            out[k] = e[k].clone()
        }
    }
    out
}
struct Port;
fn run(raw: String, f: fn(V) -> Res, lnurl: bool) -> String {
    let result = serde_json::from_str(&raw)
        .map_err(|_| "Invalid JSON")
        .and_then(f);
    let (status, body) = match result {
        Ok(x) => (200, x),
        Err(reason) if lnurl => (200, json!({"status":"ERROR","reason":reason})),
        Err(reason) => (400, json!({"detail":reason})),
    };
    json!({"status":status,"headers":{"cache-control":"private, no-store"},"body":body}).to_string()
}
impl Guest for Port {
    fn recover(s: String) -> String {
        run(s, recover, false)
    }
    fn manage(s: String) -> String {
        run(s, manage, false)
    }
    fn dashboard(s: String) -> String {
        run(s, dashboard, false)
    }
    fn show(s: String) -> String {
        run(s, show, false)
    }
    fn submit(s: String) -> String {
        run(s, submit, false)
    }
    fn receipt(s: String) -> String {
        run(s, receipt, false)
    }
    fn authorize(s: String) -> String {
        run(s, authorize, false)
    }
    fn settle(s: String) -> String {
        run(s, settle, false)
    }
}
export!(Port);
#[test]
fn public_data_omits_keys() {
    let row = json!({"title":"shop","secret":"redact","k1":"redact","wallet":"redact","access":"redact","privateKey":"redact"});
    assert_eq!(public(&row), json!({"title":"shop"}));
}
#[test]
fn rejects_bad_amounts() {
    for x in [
        json!({"n":-1}),
        json!({"n":0}),
        json!({"n":"NaN"}),
        json!({"n":101}),
    ] {
        assert!(bounded(&x, "n", 100).is_err())
    }
    assert_eq!(bounded(&json!({"n":"100"}), "n", 100), Ok(100));
}

fn configure(e: &mut V, v: &V) -> Res<()> {
    e["channel"] = json!(field(v, "channel")?);
    e["clientId"] = json!(field(v, "clientId")?);
    e["clientSecret"] = json!(field(v, "clientSecret")?);
    let cur = field(v, "currency")?.to_uppercase();
    e["currency"] = json!(cur);
    e["amount"] = json!(bounded(v, "amount", 100000000)?);
    Ok(())
}
fn callback(e: &V) -> String {
    format!(
        "{}/api/v1/ext/streamnotify/oauth/{}",
        text(e, "origin"),
        text(e, "id")
    )
}
fn form(pairs: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}
fn admin(v: V) -> Res {
    let key = field(&v, "id")?;
    match text(&v, "action") {
        "check" => {
            let order = field(&v, "order")?;
            let o = get(O, order, None)?;
            if o["parent"] != key || !matches!(text(&o, "status"), "pending" | "failed") {
                return Err("No unresolved payment");
            }
            if o["provider"] != "onchain" {
                // Refresh the existing payment, then verify its source binding
                // with invoice-status before permitting any delivery.
                h::refresh_payment(&h::RefreshPaymentRequest {
                    wallet_id: field(&o, "wallet")?.into(),
                    checking_id: field(&o, "hash")?.into(),
                });
            }
            return receipt(json!({"id":order}));
        }
        "retry" => {
            let e = active(key)?;
            let o = get(O, field(&v, "order")?, None)?;
            if o["parent"] != key || !retryable(&o) {
                return Err("Delivery cannot be retried");
            }
            if account_changed(&e, &o)
                && (v["reviewAccount"] != e["account"] || v["reviewChannel"] != e["channel"])
            {
                return Err("Account changed. Confirm the new destination before sending");
            }
            return after(&e, &o);
        }
        "redact" => {
            let row = change(O, field(&v, "order")?, |o| {
                if o["parent"] != key || o["delivery"] != "delivered" {
                    return Err("Unresolved donation");
                }
                o["details"] = V::Null;
                Ok(())
            })?;
            return Ok(owner_view(row));
        }
        "archive" => {
            change(E, key, |e| {
                if e["active"] == true {
                    return Err("Pause the service before archiving");
                }
                if v["confirmation"] != "ARCHIVE" {
                    return Err(
                        "Confirm credentials can be erased and unresolved donations will no longer produce alerts",
                    );
                }
                e["active"] = json!(false);
                e["archived"] = json!(true);
                for k in [
                    "access",
                    "refresh",
                    "clientSecret",
                    "oauth",
                    "exchanging",
                    "account",
                    "connected",
                ] {
                    e[k] = V::Null;
                }
                Ok(())
            })?;
            return Ok(json!({"ok":true}));
        }
        _ => {}
    }
    if v["action"] != "connect" {
        return Err("Unknown action");
    }
    let state = id();
    let e = change(E, field(&v, "id")?, |e| {
        if e["active"] != true {
            return Err("Disabled");
        }
        e["oauth"] = json!(state);
        e["exchanging"] = V::Null;
        e["until"] = json!(now() + 600);
        Ok(())
    })?;
    let qs = form(&[
        ("client_id", field(&e, "clientId")?),
        ("state", &state),
        ("scope", "donations.create"),
        ("response_type", "code"),
        ("redirect_uri", &callback(&e)),
    ]);
    Ok(json!({"url":format!("https://streamlabs.com/api/v1.0/authorize/?{qs}")}))
}
fn authorize(v: V) -> Res {
    let key = field(&v, "id")?;
    let code = field(&v, "code")?;
    let state = field(&v, "state")?;
    let e = change(E, key, |e| {
        if e["active"] != true || e["oauth"] != state || num(e, "until") < now() {
            return Err("Invalid state");
        }
        e["oauth"] = V::Null;
        e["exchanging"] = json!(state);
        Ok(())
    })?;
    let data = form(&[
        ("grant_type", "authorization_code"),
        ("code", code),
        ("client_id", field(&e, "clientId")?),
        ("client_secret", field(&e, "clientSecret")?),
        ("redirect_uri", &callback(&e)),
    ]);
    let result = token(data)?;
    change(E, key, |e| {
        if e["active"] != true || e["exchanging"] != state {
            return Err("Request superseded");
        }
        e["refresh"] = V::Null;
        save_tokens(e, &result, now())?;
        e["connected"] = json!(true);
        e["exchanging"] = V::Null;
        e["account"] = json!(id());
        Ok(())
    })?;
    Ok(json!({"connected":true}))
}
fn payment_method<'a>(e: &'a V, method: &str) -> Res<(&'a str, &'static str)> {
    match (method, e["provider"] == "onchain") {
        ("lightning" | "", false) => Ok((field(e, "wallet")?, "")),
        ("onchain" | "", true) => Ok((field(e, "wallet")?, "onchain")),
        ("onchain", false) => Ok((field(e, "chain")?, "onchain")),
        _ => Err("Unsupported payment method"),
    }
}
fn attempt_order(attempt: &str, t: Option<&str>) -> Res<Option<V>> {
    let r = h::storage_get_paginated(&h::StoragePaginatedRequest {
        table: O.into(),
        filters_json: json!({"attempt":attempt}).to_string(),
        search: String::new(),
        search_fields: vec![],
        sort_by: "id".into(),
        descending: false,
        limit: 1,
        offset: 0,
        tx_id: t.map(Into::into),
    });
    let page: Vec<V> = serde_json::from_str(&r.rows_json).map_err(|_| "Invalid checkout list")?;
    page.first().map(decode).transpose()
}
fn checkout(e: &V, o: &V) -> Res {
    if o["status"] == "issuing" {
        return Err(
            "Checkout issuance uncertain. Contact the streamer before attempting another donation",
        );
    }
    let key = field(o, "id")?;
    let mut out = json!({"id":key,"amount":o["amount"],"status":o["status"],"successAction":{"tag":"url","description":"View receipt","url":format!("{}/ext/{APP}/r/{key}",text(e,"origin"))}});
    if o["status"] == "pending" {
        if o["depositSeen"] == true {
            out["received"] = o["received"].clone();
            out["confirmed"] = o["confirmed"].clone();
        } else if o["review"] == true {
            out["review"] = json!(true);
        } else {
            out["pr"] = o["pr"].clone();
        }
    }
    Ok(out)
}
fn same_request(prior: &V, next: &V) -> bool {
    ["parent", "wallet", "provider", "amount", "attempt"]
        .iter()
        .all(|k| prior[k] == next[k])
        && prior["details"]["name"] == next["details"]["name"]
        && prior["details"]["message"] == next["details"]["message"]
}
fn submit(v: V) -> Res {
    let e = get(E, field(&v, "id")?, None)?;
    let attempt = field(&v, "attempt")?;
    if attempt.len() != 32 || !attempt.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid checkout attempt");
    }
    if v["recoverOnly"] == true {
        // The private attempt ID may be all that survived a lost response.
        // Look up an existing receipt without issuing or modifying anything.
        let prior = attempt_order(attempt, None)?.filter(|o| o["parent"] == e["id"]);
        return Ok(json!({"id": prior.map(|o|o["id"].clone())}));
    }
    let sats = bounded(&v, "sats", 100000000)?;
    let (wallet, provider) = payment_method(&e, text(&v, "method"))?;
    let name = field(&v, "name")?;
    let message = text(&v, "comment");
    if name.chars().count() > 25 || message.chars().count() > 255 {
        return Err("Name or message too long");
    }
    let mut o = json!({"id":id(),"parent":e["id"],"wallet":wallet,"provider":provider,"amount":sats,"msat":sats*1000,"attempt":attempt,"created":now(),"status":"issuing","account":e["account"],"channel":e["channel"],"service":e["title"],"details":{"name":name,"message":message}});
    if let Some(prior) = attempt_order(attempt, None)? {
        if !same_request(&prior, &o) {
            return Err("Checkout details changed. Review the original request first");
        }
        // An event may have been missed while the donor was away. Recheck
        // settlement before returning a stored invoice or address.
        let current = checked_order(field(&prior, "id")?)?;
        return checkout(&e, &current);
    }
    if e["active"] != true || e["connected"] != true {
        return Err("Service unavailable");
    }
    if sats < num(&e, "amount") {
        return Err("Below minimum");
    }
    let currency = field(&e, "currency")?;
    let fiat = lnbits::extension::utils_currencies::sats_to_fiat(
        &lnbits::extension::utils_currencies::Conversion {
            amount: sats as f64,
            currency: currency.into(),
        },
    )
    .amount;
    if !fiat.is_finite() || fiat <= 0.0 {
        return Err("Donation below currency precision");
    }
    o["details"]["fiat"] = json!(fiat);
    o["details"]["currency"] = json!(currency);
    // Claim the attempt before issuing either payment request. A trap leaves
    // an issuing record, so a replay cannot create a second payable charge.
    tx(|t| {
        let current = get(E, field(&e, "id")?, Some(t))?;
        if current["active"] != true
            || current["connected"] != true
            || current["account"] != e["account"]
            || current["amount"] != e["amount"]
            || current["channel"] != e["channel"]
        {
            return Err("Service changed. Refresh first");
        }
        if attempt_order(attempt, Some(t))?.is_some() {
            return Err("Checkout in progress. Retry with original details");
        }
        put(O, &o, Some(t))
    })?;
    issue(&e, &mut o)
}
#[test]
fn checkouts_bind_the_method_and_original_details() {
    let e = json!({"wallet":"lightning","chain":"chain","origin":"https://example.org"});
    assert_eq!(payment_method(&e, "lightning"), Ok(("lightning", "")));
    assert_eq!(payment_method(&e, "onchain"), Ok(("chain", "onchain")));
    assert!(payment_method(&e, "other").is_err());
    let mut o = json!({"id":"one","parent":"e","wallet":"chain","provider":"onchain","amount":10,"details":{"name":"S","message":"hi","fiat":10},"attempt":"nonce","status":"issuing","pr":"bitcoin:test"});
    assert!(checkout(&e, &o).is_err());
    let mut replay = o.clone();
    replay["details"]["fiat"] = json!(20);
    assert!(same_request(&o, &replay));
    for field in [
        "parent", "wallet", "provider", "amount", "attempt", "details",
    ] {
        let mut bad = replay.clone();
        bad[field] = V::Null;
        assert!(!same_request(&o, &bad));
    }
    o["status"] = json!("pending");
    assert_eq!(checkout(&e, &o).unwrap()["pr"], "bitcoin:test");
    o["depositSeen"] = json!(true);
    assert!(checkout(&e, &o).unwrap()["pr"].is_null());
    o["depositSeen"] = json!(false);
    o["status"] = json!("paid");
    assert!(checkout(&e, &o).unwrap()["pr"].is_null());
}

fn retryable(o: &V) -> bool {
    o["status"] == "paid" && matches!(text(o, "delivery"), "rejected" | "queued" | "reauthorize")
}
fn save_tokens(e: &mut V, r: &V, time: u64) -> Res<()> {
    e["access"] = json!(field(r, "access_token")?);
    if !text(r, "refresh_token").is_empty() {
        e["refresh"] = json!(field(r, "refresh_token")?);
    }
    e["expires"] = match num(r, "expires_in") {
        0 => V::Null,
        n => json!(time.saturating_add(n)),
    };
    Ok(())
}
fn post(endpoint: &str, body: String) -> h::HttpResponseData {
    h::http_request(&h::HttpRequestOptions {
        url: format!("https://streamlabs.com/api/v1.0/{endpoint}"),
        method: "POST".into(),
        headers: vec![(
            "Content-Type".into(),
            "application/x-www-form-urlencoded".into(),
        )],
        body: Some(body),
    })
}
fn token(body: String) -> Res {
    let res = post("token", body);
    if !(200..300).contains(&res.status_code) {
        return Err("Streamlabs authentication failed");
    }
    serde_json::from_str(&res.body).map_err(|_| "Invalid authorization response")
}
fn refresh(e: &V) -> Res {
    let data = form(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", field(e, "refresh")?),
        ("client_id", field(e, "clientId")?),
        ("client_secret", field(e, "clientSecret")?),
        ("redirect_uri", &callback(e)),
    ]);
    let r = token(data)?;
    change(E, field(e, "id")?, |current| {
        if current["access"] != e["access"]
            || current["account"] != e["account"]
            || current["refresh"] != e["refresh"]
            || current["active"] != true
        {
            return Err("Token changed");
        }
        save_tokens(current, &r, now())
    })
}
fn classify(status: u16, body: &str) -> (&'static str, V) {
    if (200..300).contains(&status) {
        let v: V = serde_json::from_str(body).unwrap_or_default();
        if !text(&v, "donation_id").is_empty() || num(&v, "donation_id") > 0 {
            return ("delivered", v["donation_id"].clone());
        }
    }
    (
        match status {
            401 => "reauthorize",
            400 | 403 | 422 | 429 => "rejected",
            _ => "uncertain",
        },
        V::Null,
    )
}
fn after(e: &V, o: &V) -> Res {
    let key = field(o, "id")?;
    if e["active"] != true || e["connected"] != true {
        return Err("Connect service to deliver");
    }
    let mut account = e.clone();
    let mut refreshed = false;
    loop {
        if !refreshed && num(&account, "expires") > 0 && num(&account, "expires") <= now() + 30 {
            account = refresh(&account)?;
            refreshed = true;
        }
        let data = form(&[
            ("name", field(&o["details"], "name")?),
            ("message", text(&o["details"], "message")),
            ("identifier", "LNbits"),
            ("amount", &o["details"]["fiat"].to_string()),
            ("currency", field(&o["details"], "currency")?),
            ("access_token", field(&account, "access")?),
        ]);
        // A trap or timeout after this commit is an ambiguous external effect.
        tx(|t| {
            let current = get(E, field(&account, "id")?, Some(t))?;
            if current["active"] != true
                || current["account"] != account["account"]
                || current["access"] != account["access"]
                || current["channel"] != account["channel"]
            {
                return Err("Account changed. Review donation before retrying");
            }
            let mut row = get(O, key, Some(t))?;
            if !retryable(&row) {
                return Err("Already attempted");
            }
            row["delivery"] = json!("sending");
            row["attempts"] = json!(num(&row, "attempts") + 1);
            put(O, &row, Some(t))
        })?;
        let r = post("donations", data);
        let (state, provider) = classify(r.status_code, &r.body);
        change(O, key, |row| {
            row["delivery"] = json!(state);
            row["providerId"] = provider;
            row["httpStatus"] = json!(r.status_code);
            Ok(())
        })?;
        if state == "reauthorize" && !refreshed && account["refresh"].is_string() {
            account = refresh(&account)?;
            refreshed = true;
            continue;
        }
        return Ok(json!({"delivery":state}));
    }
}
#[test]
fn refresh_rotation_and_redaction() {
    let mut e = json!({"refresh":"old"});
    save_tokens(&mut e, &json!({"access_token":"s","expires_in":10}), 50).unwrap();
    assert_eq!(e["expires"], 60);
    assert_eq!(e["refresh"], "old");
    save_tokens(
        &mut e,
        &json!({"access_token":"t","refresh_token":"rotated"}),
        80,
    )
    .unwrap();
    assert_eq!(e["refresh"], "rotated");
    assert_eq!(owner_view(e), json!({"expires":null}));
}
#[test]
fn ambiguous_delivery_is_never_retried() {
    for code in [200, 408, 500, 502, 504] {
        let (state, _) = classify(code, "{}");
        assert_eq!(state, "uncertain");
        assert!(!retryable(&json!({"status":"paid","delivery":state})));
    }
    for state in ["sending", "delivered"] {
        assert!(!retryable(&json!({"status":"paid","delivery":state})))
    }
    assert_eq!(classify(429, "").0, "rejected");
}
#[test]
fn form_escapes_separators() {
    assert_eq!(form(&[("name", "Joe&X")]), "name=Joe%26X")
}

use lnbits::extension::onchain;
fn reserve_chain(o: &V, e: &V) -> Res {
    let key = field(o, "id")?.to_owned();
    let r = onchain::reserve_address_public(&onchain::ReservePublicRequest {
        table: O.into(),
        source_id: field(e, "id")?.into(),
        checkout_id: key.clone(),
    });
    let n = num(o, "amount");
    let pr = format!(
        "bitcoin:{}?amount={}.{:08}",
        r.address,
        n / 100000000,
        n % 100000000
    );
    let saved = change(O, &key, |saved| {
        if saved["status"] != "issuing" {
            return Err("Checkout changed");
        }
        saved["address"] = json!(r.address);
        saved["pr"] = json!(pr);
        saved["statusToken"] = json!(r.status_token);
        saved["status"] = json!("pending");
        Ok(())
    })?;
    checkout(e, &saved)
}
fn chain_status(o: &V) -> Res {
    let r = onchain::payment_status(&onchain::StatusRequest {
        wallet_id: field(o, "wallet")?.into(),
        source_id: field(o, "parent")?.into(),
        checkout_id: field(o, "id")?.into(),
        address: field(o, "address")?.into(),
        status_token: Some(field(o, "statusToken")?.into()),
    });
    let key = field(o, "id")?;
    if num(o, "amount") > 0 && r.confirmed_sat >= num(o, "amount") {
        fulfill(key)?;
    } else if (r.received_sat > 0 || o["depositSeen"] == true)
        && (num(o, "received") != r.received_sat || num(o, "confirmed") != r.confirmed_sat)
    {
        // Once any deposit appears, never present the full charge again,
        // even if replacement or reorganization later removes that payment.
        change(O, key, |current| {
            if current["status"] == "pending" && num(current, "scan") <= r.checked_at {
                current["depositSeen"] = json!(true);
                current["received"] = json!(r.received_sat);
                current["confirmed"] = json!(r.confirmed_sat);
                current["scan"] = json!(r.checked_at);
            }
            Ok(())
        })?;
    }
    get(O, key, None)
}

fn issue(e: &V, o: &mut V) -> Res {
    if o["provider"] == "onchain" {
        return reserve_chain(o, e);
    }
    let amount = num(o, "amount");
    let source_id = field(o, "id")?.to_owned();
    let memo = field(e, "title")?.to_owned();
    let (hash, pr, msat) = {
        let inv = h::create_invoice_public(&h::InvoicePublicRequest {
            source_id: source_id.clone(),
            amount: amount as f64,
            currency: "sat".into(),
            memo,
            extra: vec![],
            description_hash: None,
            unhashed_description: None,
        });
        (inv.payment_hash, inv.payment_request, amount * 1000)
    };
    if hash.is_empty() || pr.is_empty() || msat == 0 {
        return Err("Invoice binding unavailable");
    }
    o["hash"] = json!(hash);
    o["pr"] = json!(pr);
    o["msat"] = json!(msat);
    o["status"] = json!("pending");
    change(O, &source_id, |r| {
        if r["status"] != "issuing" {
            return Err("Invoice changed");
        }
        *r = o.clone();
        Ok(())
    })?;
    checkout(e, o)
}
fn matches(o: &V, event: &V) -> bool {
    event["status"] == "success"
        && event["pending"] == false
        && event["extension"] == APP
        && event["walletId"] == o["wallet"]
        && event["paymentHash"] == o["hash"]
        && event["amount"] == o["msat"]
        && event["extra"]["source_id"] == o["id"]
        && num(o, "msat") > 0
        && !text(o, "hash").is_empty()
}
fn settle(event: V) -> Res {
    let key = field(&event["extra"], "source_id")?;
    let o = get(O, key, None)?;
    if !matches(&o, &event) {
        return Err("Unrelated payment");
    }
    fulfill(key)?;
    Ok(json!({"ok":true}))
}
fn fulfill(key: &str) -> Res<()> {
    let changed = tx(|t| {
        let mut o = get(O, key, Some(t))?;
        if !matches!(text(&o, "status"), "pending" | "failed") {
            return Ok(None);
        }
        let e = get(E, field(&o, "parent")?, Some(t))?;
        o["status"] = json!("paid");
        o["settled"] = json!(now());
        o["delivery"] = json!("queued");
        put(O, &o, Some(t))?;
        Ok(Some((e, o)))
    })?;
    if let Some((e, o)) = changed
        && e["active"] == true
        && e["connected"] == true
        && !account_changed(&e, &o)
    {
        after(&e, &o)?;
    }
    Ok(())
}
fn checked_order(key: &str) -> Res {
    let o = get(O, key, None)?;
    if o["status"] == "pending" && o["provider"] == "onchain" {
        return chain_status(&o);
    }
    if matches!(text(&o, "status"), "pending" | "failed") && text(&o, "provider").is_empty() {
        let s = h::invoice_status(&h::InvoiceStatusRequest {
            payment_hash: field(&o, "hash")?.into(),
            source_id: key.into(),
        });
        let exact = i128::from(s.amount_msat) == i128::from(num(&o, "msat"));
        if s.paid && !s.failed && !s.pending && exact {
            fulfill(key)?;
        } else if s.failed && !s.pending && !s.paid {
            change(O, key, |row| {
                if row["status"] == "pending" {
                    row["status"] = json!("failed");
                }
                Ok(())
            })?;
        } else if !s.pending || s.failed || s.paid || !exact {
            change(O, key, |row| {
                if row["status"] == "pending" {
                    row["review"] = json!(true);
                }
                Ok(())
            })?;
        }
        // A concurrent invoice-paid event can change the stored state while
        // we ask core. Return the committed state, not the pre-check snapshot.
        return get(O, key, None);
    }
    Ok(o)
}
fn receipt(v: V) -> Res {
    let o = checked_order(field(&v, "id")?)?;
    let mut out = json!({"status":o["status"],"amount":o["amount"]});
    if o["status"] == "pending" {
        if o["depositSeen"] == true {
            out["received"] = o["received"].clone();
            out["confirmed"] = o["confirmed"].clone();
        } else if o["review"] == true {
            out["review"] = json!(true);
        } else {
            out["pr"] = o["pr"].clone();
        }
    }
    if o["status"] == "paid" {
        out["channel"] = o["channel"].clone();
        out["delivery"] = o["delivery"].clone();
    }
    Ok(out)
}
#[test]
fn settlement_is_bound_to_the_invoice() {
    let o = json!({"wallet":"w","hash":"h","id":"a","msat":1000});
    let v = json!({"walletId":"w","paymentHash":"h","extension":APP,"status":"success","amount":1000,"pending":false,"extra":{"source_id":"a"}});
    assert!(matches(&o, &v));
    for k in [
        "walletId",
        "paymentHash",
        "extension",
        "status",
        "amount",
        "pending",
        "extra",
    ] {
        let mut bad = v.clone();
        bad[k] = V::Null;
        assert!(!matches(&o, &bad))
    }
}

fn show(v: V) -> Res {
    let e = active(field(&v, "id")?)?;
    let mut out = public(&e);
    out["methods"] = if e["provider"] == "onchain" {
        json!(["onchain"])
    } else if !text(&e, "chain").is_empty() {
        json!(["lightning", "onchain"])
    } else {
        json!(["lightning"])
    };
    out["ready"] = json!(e["connected"] == true);
    Ok(out)
}

use lnbits::extension::scheduler;
fn ensure_schedule() -> Res<()> {
    let list = scheduler::list_schedules(&scheduler::ListRequest {
        scope: "user".into(),
        limit: 100,
        offset: 0,
    });
    let jobs: Vec<V> =
        serde_json::from_str(&list.schedules_json).map_err(|_| "Invalid schedule list")?;
    if jobs.iter().any(|j| j["handler"] == "recover") {
        return Ok(());
    }
    scheduler::set_schedule(&scheduler::Settings {
        id: None,
        handler: "recover".into(),
        cron_expression: "* * * * *".into(),
        timezone: "UTC".into(),
        payload_json: "{}".into(),
        enabled: true,
        scope: "user".into(),
    });
    Ok(())
}
// Rotate the first checked row so that a stale scanner cannot prevent the
// next job from processing other donations. Paid alerts are never requeued.
fn recover(_: V) -> Res {
    let mut request = h::StoragePaginatedRequest {
        table: O.into(),
        filters_json: json!({"provider":"onchain","state":"pending"}).to_string(),
        search: String::new(),
        search_fields: vec![],
        sort_by: "id".into(),
        descending: false,
        limit: 1,
        offset: 0,
        tx_id: None,
    };
    let total = h::storage_get_paginated(&request).total;
    if total == 0 {
        return Ok(json!({"checked":0}));
    }
    request.offset = (now() / 60 % total) as u32;
    let r = h::storage_get_paginated(&request);
    let page: Vec<V> =
        serde_json::from_str(&r.rows_json).map_err(|_| "Invalid pending donations")?;
    if let Some(row) = page.first() {
        receipt(json!({"id":field(row,"id")?}))?;
    }
    Ok(json!({"checked":page.len()}))
}
