//! Paging: the page links generated from the feed's `next` link, and the page a feed
//! URL asks for.

/// Page `n`'s link, generated from the first `next` link: the page parameter gets `n`
/// substituted and everything else in the URL stays as the server wrote it. The page
/// parameter is the conventional `page` key when the link has one, and otherwise the key
/// whose value is `from` (the page that link points at). Matching on the value alone is
/// unsafe: a Calibre magic shelf sends
/// `catalog?magicShelfId=2&page=2&size=50`, where the shelf id and the page are both 2,
/// so a value match rewrote the id — page 3 of the "Free use" shelf opened shelf 3.
pub fn page_link(next: &str, from: usize, n: usize) -> Option<String> {
    let mut u = url::Url::parse(next).ok()?;
    let query = u.query()?.to_string();
    let key = u
        .query_pairs()
        .into_owned()
        .find(|(k, _)| k == "page")
        .map(|(k, _)| k)
        .or_else(|| {
            let hits: Vec<String> = u
                .query_pairs()
                .into_owned()
                .filter(|(_, v)| v.parse::<usize>() == Ok(from))
                .map(|(k, _)| k)
                .collect();
            (hits.len() == 1).then(|| hits[0].clone())
        })?;
    let parts: Vec<String> = query
        .split('&')
        .map(|kv| match kv.split_once('=') {
            Some((k, _)) if k == key.as_str() => format!("{k}={n}"),
            _ => kv.to_string(),
        })
        .collect();
    u.set_query(Some(&parts.join("&")));
    Some(u.to_string())
}

/// The page a feed URL asks for: its numeric `page` query parameter, when present.
pub fn page_in_url(url: &str) -> Option<usize> {
    let u = url::Url::parse(url).ok()?;
    u.query()?
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == "page")
        .and_then(|(_, v)| v.parse::<usize>().ok())
}
