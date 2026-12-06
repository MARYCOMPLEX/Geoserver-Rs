//! Hypermedia [`OgcLink`] builders (`self`, `alternate`, `next`, `prev`, etc.) (`OAC-05`, `OAC-08`).

use crate::common::negotiation::ResponseFormat;
use crate::OgcLink;

/// Construct an [`OgcLink`] with the core fields.
#[must_use]
pub fn link(
    href: impl Into<String>,
    rel: impl Into<String>,
    media_type: Option<&str>,
    title: Option<impl Into<String>>,
) -> OgcLink {
    OgcLink {
        href: href.into(),
        rel: rel.into(),
        media_type: media_type.map(ToOwned::to_owned),
        title: title.map(Into::into),
        hreflang: None,
    }
}

/// Build `self` and `alternate` links for a resource supporting `formats` (`OAC-05`).
#[must_use]
pub fn self_and_alternate_links(
    base_href: &str,
    extra_query: &[(String, String)],
    current: ResponseFormat,
    formats: &[ResponseFormat],
    resource_title: &str,
) -> Vec<OgcLink> {
    let mut links = Vec::with_capacity(formats.len());
    for &fmt in formats {
        let rel = if fmt == current { "self" } else { "alternate" };
        let href = build_url_with_format(base_href, extra_query, fmt);
        links.push(link(
            href,
            rel,
            Some(fmt.media_type()),
            Some(format!("{resource_title} as {}", fmt.label())),
        ));
    }
    links
}

/// Build `prev` and `next` pagination links for offset/limit responses (`OAC-08`).
#[must_use]
pub fn pagination_links(
    base_href: &str,
    extra_query: &[(String, String)],
    current: ResponseFormat,
    offset: u64,
    limit: u64,
    returned: u64,
    matched: Option<u64>,
) -> Vec<OgcLink> {
    let mut links = Vec::new();
    let filtered_base: Vec<(String, String)> = extra_query
        .iter()
        .filter(|(k, _)| k != "offset" && k != "limit" && k != "f")
        .cloned()
        .collect();

    if offset > 0 {
        let prev_offset = offset.saturating_sub(limit);
        let mut q = filtered_base.clone();
        q.push(("offset".to_owned(), prev_offset.to_string()));
        q.push(("limit".to_owned(), limit.to_string()));
        links.push(link(
            build_url_with_format(base_href, &q, current),
            "prev",
            Some(current.media_type()),
            Some("Previous page"),
        ));
    }

    let has_next = match matched {
        Some(total) => offset.saturating_add(returned) < total,
        None => returned >= limit && limit > 0,
    };

    if has_next {
        let next_offset = offset.saturating_add(limit);
        let mut q = filtered_base;
        q.push(("offset".to_owned(), next_offset.to_string()));
        q.push(("limit".to_owned(), limit.to_string()));
        links.push(link(
            build_url_with_format(base_href, &q, current),
            "next",
            Some(current.media_type()),
            Some("Next page"),
        ));
    }

    links
}

/// Append `?f=<token>` and extra query parameters safely using percent encoding.
#[must_use]
pub fn build_url_with_format(
    base_href: &str,
    extra_query: &[(String, String)],
    format: ResponseFormat,
) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in extra_query {
        if k != "f" {
            serializer.append_pair(k, v);
        }
    }
    serializer.append_pair("f", format.query_token());
    let qs = serializer.finish();
    if base_href.contains('?') {
        format!("{base_href}&{qs}")
    } else {
        format!("{base_href}?{qs}")
    }
}
