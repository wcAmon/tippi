use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SearchResult {
    pub title: String,
    pub url: String,
    pub content: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SearchOutcome {
    pub answer: Option<String>,
    pub results: Vec<SearchResult>,
}

#[derive(Debug, Serialize)]
struct TavilyRequest<'a> {
    query: &'a str,
    max_results: u8,
    include_answer: bool,
    search_depth: &'a str,
}

#[derive(Debug, Deserialize)]
struct TavilyResponse {
    #[serde(default)]
    answer: Option<String>,
    #[serde(default)]
    results: Vec<TavilyResult>,
}

#[derive(Debug, Deserialize)]
struct TavilyResult {
    title: String,
    url: String,
    #[serde(default)]
    content: String,
}

pub async fn tavily_search(
    http: &reqwest::Client,
    api_key: &str,
    query: &str,
    max_results: u8,
) -> anyhow::Result<SearchOutcome> {
    let req = TavilyRequest {
        query,
        max_results,
        include_answer: true,
        search_depth: "basic",
    };
    let resp = http
        .post("https://api.tavily.com/search")
        .bearer_auth(api_key)
        .json(&req)
        .send()
        .await?;
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        anyhow::bail!("Tavily HTTP {status}: {text}");
    }
    let resp = serde_json::from_str::<TavilyResponse>(&text)?;
    Ok(SearchOutcome {
        answer: resp.answer,
        results: resp
            .results
            .into_iter()
            .map(|r| SearchResult {
                title: r.title,
                url: r.url,
                content: r.content,
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tavily_request_body_does_not_embed_api_key() {
        let req = TavilyRequest {
            query: "test",
            max_results: 3,
            include_answer: true,
            search_depth: "basic",
        };
        let value = serde_json::to_value(req).unwrap();
        assert_eq!(value.get("api_key"), None);
        assert_eq!(value["query"], json!("test"));
    }
}
