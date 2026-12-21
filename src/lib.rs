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
    let row = json!({"id":field(v,"id")?,"wallet":text(v,"wallet"),"parent":text(v,"parent"),"provider":text(v,"provider"),"data_json":v.to_string()});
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
        limit: 100,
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
    ] {
        v.as_object_mut().unwrap().remove(k);
    }
    v
}
fn dashboard(v: V) -> Res {
    let offset = num(&v, "offset").min(1_000_000) as u32;
    let entries: Vec<_> = rows(E, json!({}), offset)?
        .into_iter()
        .map(owner_view)
        .collect();
    let orders: Vec<_> = rows(O, json!({}), offset)?
        .into_iter()
        .map(owner_view)
        .collect();
    Ok(json!({"entries":entries,"orders":orders,"wallets":wallet_list()}))
}
fn manage(v: V) -> Res {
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
            configure(&mut e, &v)?;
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
        "retry" => {
            let e = active(key)?;
            let o = get(O, field(&v, "order")?, None)?;
            if o["parent"] != key || !retryable(&o) {
                return Err("Delivery cannot be retried");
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
                e["active"] = json!(false);
                e["archived"] = json!(true);
                for k in ["access", "refresh", "clientSecret", "oauth", "connected"] {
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
        if !e["oauth"].is_null() {
            return Err("Request superseded");
        }
        e["refresh"] = V::Null;
        save_tokens(e, &result, now())?;
        e["connected"] = json!(true);
        Ok(())
    })?;
    Ok(json!({"connected":true}))
}
fn submit(v: V) -> Res {
    let e = active(field(&v, "id")?)?;
    let sats = bounded(&v, "sats", 100000000)?;
    if sats < num(&e, "amount") {
        return Err("Below minimum");
    }
    if e["connected"] != true {
        return Err("Connect Streamlabs before accepting donations");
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
    order(
        &e,
        sats,
        json!({"currency":currency,"fiat":fiat,"name":field(&v,"name")?.chars().take(25).collect::<String>(),"message":text(&v,"comment").chars().take(255).collect::<String>()}),
    )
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
        if current["access"] != e["access"] || current["active"] != true {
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
        change(O, key, |row| {
            if !retryable(row) {
                return Err("Already attempted");
            }
            row["delivery"] = json!("sending");
            row["attempts"] = json!(num(row, "attempts") + 1);
            Ok(())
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
fn reserve_chain(o: &mut V, e: &V) -> Res {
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
    change(O, &key, |saved| {
        if saved["status"] != "issuing" {
            return Err("Checkout changed");
        }
        saved["address"] = json!(r.address);
        saved["statusToken"] = json!(r.status_token);
        saved["status"] = json!("pending");
        Ok(())
    })?;
    Ok(
        json!({"id":key,"pr":pr,"amount":n,"successAction":{"url":format!("{}/ext/streamnotify/r/{key}",text(e,"origin"))}}),
    )
}
fn confirmed(o: &V) -> Res<bool> {
    let r = onchain::payment_status(&onchain::StatusRequest {
        wallet_id: field(o, "wallet")?.into(),
        source_id: field(o, "parent")?.into(),
        checkout_id: field(o, "id")?.into(),
        address: field(o, "address")?.into(),
        status_token: Some(field(o, "statusToken")?.into()),
    });
    Ok(num(o, "amount") > 0 && r.confirmed_sat >= num(o, "amount"))
}

fn order(e: &V, amount: u64, details: V) -> Res {
    if amount == 0 || amount > 2_100_000_000_000_000 {
        return Err("Invalid invoice amount");
    }
    let mut o = json!({"id":id(),"parent":e["id"],"wallet":e["wallet"],"provider":text(e,"provider"),"amount":amount,"msat":amount*1000,"created":now(),"status":"issuing","details":details});
    reserve(e, &o)?;
    if e["provider"] == "onchain" {
        return reserve_chain(&mut o, e);
    }
    let source_id = field(&o, "id")?.to_owned();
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
    Ok(
        json!({"id":source_id,"pr":pr,"amount":amount,"routes":[],"successAction":{"tag":"url","description":"View receipt","url":format!("{}/ext/{APP}/r/{source_id}",text(e,"origin"))}}),
    )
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
        if o["status"] != "pending" {
            return Ok(None);
        }
        let e = get(E, field(&o, "parent")?, Some(t))?;
        o["status"] = json!("paid");
        o["settled"] = json!(now());
        o["delivery"] = json!("queued");
        put(O, &o, Some(t))?;
        Ok(Some((e, o)))
    })?;
    if let Some((e, o)) = changed {
        after(&e, &o)?;
    }
    Ok(())
}
fn receipt(v: V) -> Res {
    let key = field(&v, "id")?;
    let mut o = get(O, key, None)?;
    if o["status"] == "pending" && o["provider"] == "onchain" && confirmed(&o)? {
        fulfill(key)?;
        o = get(O, key, None)?;
    }
    if o["status"] == "pending" && text(&o, "provider").is_empty() {
        let s = h::invoice_status(&h::InvoiceStatusRequest {
            payment_hash: field(&o, "hash")?.into(),
            source_id: key.into(),
        });
        if s.failed && !s.pending && !s.paid {
            o = change(O, key, |row| {
                if row["status"] == "pending" {
                    row["status"] = json!("failed");
                }
                Ok(())
            })?;
        }
        if s.paid
            && !s.failed
            && !s.pending
            && i128::from(s.amount_msat) == i128::from(num(&o, "msat"))
        {
            fulfill(key)?;
            o = get(O, key, None)?;
        }
    }
    let mut out = json!({"status":o["status"],"amount":o["amount"]});
    if o["status"] == "paid" {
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
    Ok(public(&active(field(&v, "id")?)?))
}
fn reserve(_: &V, o: &V) -> Res<()> {
    put(O, o, None)
}
