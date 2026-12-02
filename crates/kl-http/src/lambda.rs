//! Adaptador `lambda_http` → [`Router`].

use crate::{HttpRequest, Router};
use lambda_http::request::RequestContext;
use lambda_http::{Body, Error, Request, RequestExt, Response};
use std::collections::HashMap;
use std::sync::Arc;

/// Convierte la petición de API Gateway HTTP API (payload v2).
pub fn from_lambda(req: &Request) -> HttpRequest {
    let mut headers = HashMap::new();
    for (k, v) in req.headers() {
        if let Ok(v) = v.to_str() {
            headers.insert(k.as_str().to_ascii_lowercase(), v.to_string());
        }
    }
    let query: HashMap<String, String> = req
        .query_string_parameters()
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let (authorizer, request_id, source_ip) = match req.request_context_ref() {
        Some(RequestContext::ApiGatewayV2(ctx)) => (
            ctx.authorizer
                .as_ref()
                .map(|a| a.fields.clone())
                .unwrap_or_default(),
            ctx.request_id.clone().unwrap_or_default(),
            ctx.http.source_ip.clone(),
        ),
        _ => (HashMap::new(), String::new(), None),
    };
    let body = match req.body() {
        Body::Empty => None,
        Body::Text(t) => Some(t.as_bytes().to_vec()),
        Body::Binary(b) => Some(b.clone()),
        _ => None,
    };
    HttpRequest {
        method: req.method().as_str().to_string(),
        path: req.uri().path().to_string(),
        query,
        headers,
        body,
        authorizer,
        request_id,
        source_ip,
    }
}

/// Punto de entrada de la Lambda.
pub async fn run<S: Send + Sync + 'static>(router: Router<S>) -> Result<(), Error> {
    let router = Arc::new(router);
    lambda_http::run(lambda_http::service_fn(move |req: Request| {
        let router = router.clone();
        async move {
            let r = router.handle(from_lambda(&req)).await;
            let mut b = Response::builder().status(r.status);
            for (k, v) in r.headers {
                b = b.header(k, v);
            }
            Ok::<_, Error>(b.body(Body::Text(r.body)).map_err(Box::new)?)
        }
    }))
    .await
}

/// Convierte un evento crudo de API Gateway HTTP API (payload 2.0, JSON) en [`HttpRequest`].
/// Útil para Lambdas que atienden varios tipos de evento (HTTP + Step Functions).
pub fn from_apigw_v2_json(ev: &serde_json::Value) -> Option<HttpRequest> {
    let ctx = ev.get("requestContext")?;
    let http = ctx.get("http")?;
    let method = http.get("method")?.as_str()?.to_string();
    let path = ev
        .get("rawPath")
        .and_then(|v| v.as_str())
        .or_else(|| http.get("path").and_then(|v| v.as_str()))?
        .to_string();
    let headers = ev
        .get("headers")
        .and_then(|h| h.as_object())
        .map(|h| {
            h.iter()
                .filter_map(|(k, v)| Some((k.to_ascii_lowercase(), v.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let query = ev
        .get("queryStringParameters")
        .and_then(|h| h.as_object())
        .map(|h| {
            h.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let body = ev.get("body").and_then(|b| b.as_str()).map(|b| {
        if ev
            .get("isBase64Encoded")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            decode_b64(b).unwrap_or_default()
        } else {
            b.as_bytes().to_vec()
        }
    });
    let authorizer = ctx
        .pointer("/authorizer/lambda")
        .and_then(|a| a.as_object())
        .map(|a| a.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    Some(HttpRequest {
        method,
        path,
        query,
        headers,
        body,
        authorizer,
        request_id: ctx
            .get("requestId")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        source_ip: http
            .get("sourceIp")
            .and_then(|v| v.as_str())
            .map(str::to_string),
    })
}

/// Respuesta en formato API Gateway HTTP API (payload 2.0).
pub fn to_apigw_v2_json(r: &crate::HttpResponse) -> serde_json::Value {
    let headers: serde_json::Map<String, serde_json::Value> = r
        .headers
        .iter()
        .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
        .collect();
    serde_json::json!({"statusCode": r.status, "headers": headers, "body": r.body, "isBase64Encoded": false})
}

fn decode_b64(s: &str) -> Option<Vec<u8>> {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut buf, mut bits) = (0u32, 0u8);
    for c in s.bytes().filter(|c| *c != b'=' && !c.is_ascii_whitespace()) {
        let v = T.iter().position(|x| *x == c)? as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod json_tests {
    use super::*;

    #[test]
    fn parses_apigw_v2_event() {
        let ev = serde_json::json!({
            "rawPath": "/v1/tenants", "headers": {"Content-Type": "application/json"},
            "queryStringParameters": {"a": "1"}, "body": "eyJ4IjoxfQ==", "isBase64Encoded": true,
            "requestContext": {"requestId": "r1", "http": {"method": "POST", "sourceIp": "1.2.3.4"},
                               "authorizer": {"lambda": {"role": "superadmin"}}}
        });
        let r = from_apigw_v2_json(&ev).unwrap();
        assert_eq!(r.method, "POST");
        assert_eq!(r.body.unwrap(), b"{\"x\":1}");
        assert_eq!(r.headers["content-type"], "application/json");
        assert_eq!(r.authorizer["role"], "superadmin");
        assert!(from_apigw_v2_json(&serde_json::json!({"step": "X"})).is_none());
    }
}
