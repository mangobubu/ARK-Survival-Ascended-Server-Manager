use dom_query::Document;
use reqwest::{Client, Url};
use serde::Serialize;
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
use tokio::io::AsyncWriteExt;

const SITE: &str = "https://ark-server-api.com";
const CATEGORY: &str = "/resources/categories/ark-survival-ascended.2/";
const FRAMEWORK_ID: u64 = 31;
const CACHE_AGE: Duration = Duration::from_secs(15 * 60);
pub(super) const MAX_ZIP: u64 = 128 * 1024 * 1024;
static CACHE: tokio::sync::Mutex<Option<(Instant, Vec<Resource>)>> =
    tokio::sync::Mutex::const_new(None);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Resource {
    pub(super) id: u64,
    pub(super) name: String,
    author: String,
    description: String,
    latest_version: String,
    pub(super) paid: bool,
    price: String,
    url: String,
}

#[derive(Serialize)]
pub(crate) struct Catalog {
    pub(super) items: Vec<Resource>,
    warning: Option<String>,
}

fn client() -> Result<Client, String> {
    Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(90))
        .user_agent(concat!("ASA-Server-Manager/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 5 && attempt.url().origin().ascii_serialization() == SITE
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|e| e.to_string())
}

fn resource_url(href: &str) -> Option<(u64, String)> {
    let url = Url::parse(SITE).ok()?.join(href).ok()?;
    let slug = url.path().strip_prefix("/resources/")?.strip_suffix('/')?;
    if url.origin().ascii_serialization() != SITE
        || slug.contains('/')
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let (_, id) = slug.rsplit_once('.')?;
    Some((id.parse().ok()?, url.to_string()))
}

fn parse_page(html: &str) -> Result<(Vec<Resource>, Option<Url>), String> {
    let doc = Document::from(html);
    let rows = doc.select(".structItem--resource");
    if rows.is_empty() {
        return Err("未识别到 ASA 资源列表，资源站可能暂不可用或已更改页面格式".into());
    }
    let mut items = Vec::new();
    for row in rows.iter() {
        let category = row
            .select(".structItem-parts a[href*='/resources/categories/']")
            .attr("href")
            .ok_or("资源条目缺少分类，无法确认目录完整性")?;
        let paid_category = match category.as_ref() {
            "/resources/categories/asa-paid-plugins.6/" => true,
            "/resources/categories/asa-free-plugins.5/"
            | "/resources/categories/asa-official-plugins.4/" => false,
            _ => continue,
        };
        let title = row.select(".structItem-title a[data-tp-primary]");
        let (id, url) = title
            .attr("href")
            .and_then(|href| resource_url(&href))
            .ok_or("无法识别 ASA 插件资源链接")?;
        if id == FRAMEWORK_ID {
            continue;
        }
        let name = title.text().trim().to_owned();
        if name.is_empty() {
            return Err("资源站条目缺少插件名称".into());
        }
        let price = row
            .select(".structItem-title .label--smallest")
            .text()
            .trim()
            .to_owned();
        items.push(Resource {
            id,
            name,
            url,
            author: row.attr_or("data-author", "").to_string(),
            description: row
                .select(".structItem-resourceTagLine")
                .text()
                .trim()
                .to_owned(),
            latest_version: row
                .select(".structItem-title .u-muted")
                .text()
                .trim()
                .to_owned(),
            paid: paid_category
                || !price.is_empty()
                || row
                    .select(".structItem-title .label")
                    .iter()
                    .any(|label| label.text().trim().eq_ignore_ascii_case("Paid")),
            price,
        });
    }
    let next = doc
        .select("link[rel='next'], a.pageNav-jump--next")
        .first()
        .attr("href")
        .map(|href| {
            let url = Url::parse(SITE)
                .unwrap()
                .join(&href)
                .map_err(|e| e.to_string())?;
            if url.origin().ascii_serialization() != SITE || url.path() != CATEGORY {
                return Err("资源站返回了无效的 ASA 分类分页链接".to_owned());
            }
            Ok(url)
        })
        .transpose()?;
    Ok((items, next))
}

async fn read_page(client: &Client, url: Url) -> Result<String, String> {
    let mut response = client
        .get(url)
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("读取 ASA 资源站失败：{e}"))?;
    let mut html = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if html.len() + chunk.len() > 4 * 1024 * 1024 {
            return Err("ASA 资源页面过大".into());
        }
        html.extend_from_slice(&chunk);
    }
    String::from_utf8(html).map_err(|_| "ASA 资源页面编码异常".into())
}

async fn fetch_pages() -> Result<Vec<Resource>, String> {
    let client = client()?;
    let mut next = Some(Url::parse(&format!("{SITE}{CATEGORY}")).unwrap());
    let mut pages = HashSet::new();
    let mut ids = HashSet::new();
    let mut all = Vec::new();
    while let Some(url) = next {
        if !pages.insert(url.clone()) || pages.len() > 250 {
            return Err("ASA 资源目录分页异常，未能获取完整列表".into());
        }
        let (items, following) = parse_page(&read_page(&client, url).await?)?;
        all.extend(items.into_iter().filter(|item| ids.insert(item.id)));
        next = following;
    }
    if all.is_empty() {
        return Err("未找到 ASA 插件分类中的资源".into());
    }
    Ok(all)
}

pub(crate) async fn list(refresh: bool) -> Result<Catalog, String> {
    let requested = Instant::now();
    let mut cache = CACHE.lock().await;
    if let Some((time, items)) = &*cache
        && (*time >= requested || (!refresh && time.elapsed() < CACHE_AGE))
    {
        return Ok(Catalog {
            items: items.clone(),
            warning: None,
        });
    }
    match fetch_pages().await {
        Ok(items) => {
            *cache = Some((Instant::now(), items.clone()));
            Ok(Catalog {
                items,
                warning: None,
            })
        }
        Err(error) => match &*cache {
            Some((_, items)) => Ok(Catalog {
                items: items.clone(),
                warning: Some(format!(
                    "目录刷新失败，当前显示上次获取的版本和价格。{error}"
                )),
            }),
            None => Err(error),
        },
    }
}

pub(super) async fn find(id: u64) -> Result<Resource, String> {
    list(false)
        .await?
        .items
        .into_iter()
        .find(|item| item.id == id)
        .ok_or_else(|| "该资源不在 ASA 插件目录中，请刷新目录".to_owned())
}

pub(super) struct Download {
    pub(super) zip: NamedTempFile,
    pub(super) version: String,
}

fn download_details(
    page: &Url,
    html: &str,
    catalog_version: &str,
) -> Result<(Url, String), String> {
    let doc = Document::from(html);
    if doc
        .select(".p-title-value .label")
        .iter()
        .any(|label| label.text().trim().eq_ignore_ascii_case("Paid"))
    {
        return Err("此插件现已收费，请在官网购买后导入 ZIP".into());
    }
    let href = doc
        .select(".p-title-pageAction a.button--icon--download")
        .attr("href")
        .ok_or("官网未提供公开下载按钮，请按资源页说明获取 ZIP 后导入")?;
    let url = page.join(&href).map_err(|e| e.to_string())?;
    if url.origin() != page.origin() || url.path() != format!("{}download", page.path()) {
        return Err("插件由外部站点分发，请从资源官网获取 ZIP 后导入".into());
    }
    // 部分资源详情页没有版本标签。只对官网直连下载使用同一资源的目录版本，
    // 避免回退到 PluginInfo.json 中缺少补丁号的数字版本。
    let title_version = doc.select(".p-title-value .u-muted").first().text();
    let version = match title_version.trim() {
        "" => catalog_version.trim(),
        version => version,
    };
    Ok((url, version.to_owned()))
}

pub(super) async fn download(resource: &Resource) -> Result<Download, String> {
    if resource.paid {
        return Err("请在资源官网购买并下载插件，然后导入 ZIP".into());
    }
    let client = client()?;
    let page = Url::parse(&resource.url).map_err(|e| e.to_string())?;
    let (link, version) = download_details(
        &page,
        &read_page(&client, page.clone()).await?,
        &resource.latest_version,
    )?;
    let mut response = client
        .get(link)
        .send()
        .await
        .map_err(|e| format!("下载插件失败：{e}"))?;
    if !response.status().is_success()
        || response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("text/html"))
    {
        return Err(format!(
            "资源站未提供可直接下载的 ZIP（HTTP {}）。请打开官网获取安装包后选择「导入 ZIP」。",
            response.status().as_u16()
        ));
    }
    if response.content_length().is_some_and(|n| n > MAX_ZIP) {
        return Err("插件 ZIP 超过 128 MiB".into());
    }
    let temp = NamedTempFile::new().map_err(|e| e.to_string())?;
    let mut file = tokio::fs::File::from_std(temp.reopen().map_err(|e| e.to_string())?);
    let mut size = 0;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("插件下载中断：{e}"))?
    {
        size += chunk.len() as u64;
        if size > MAX_ZIP {
            return Err("插件 ZIP 超过 128 MiB".into());
        }
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
    }
    file.flush().await.map_err(|e| e.to_string())?;
    Ok(Download { zip: temp, version })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 官网下载缺少详情版本时沿用目录补丁号并优先采用明确的详情版本() {
        let page = Url::parse("https://ark-server-api.com/resources/demo.88/").unwrap();
        let link = r#"<div class="p-title-pageAction"><a class="button--icon--download" href="/resources/demo.88/download?version=42">下载</a></div>"#;
        assert_eq!(download_details(&page, link, "1.1.3").unwrap().1, "1.1.3");
        let html = format!(
            r#"<h1 class="p-title-value">Demo <span class="u-muted">1.1.4</span></h1>{link}"#
        );
        assert_eq!(download_details(&page, &html, "1.1.3").unwrap().1, "1.1.4");
        assert!(download_details(&page, "", "1.1.3").is_err());
    }

    #[test]
    fn reads_plugin_rows_prices_versions_and_next_page_without_sidebars_or_other_software() {
        let row = |category: &str, slug: &str, price: &str| {
            format!(
                r#"
            <div class="structItem--resource" data-author="Alice">
                <div class="structItem-title"><a data-tp-primary="on" href="/resources/{slug}/">Tools &amp; Kits</a>
                    <span class="u-muted">v1.10</span><span class="label--smallest">{price}</span></div>
                <ul class="structItem-parts"><li><a href="/resources/categories/{category}/">category</a></li></ul>
            </div>"#
            )
        };
        let html = format!(
            r#"<link rel="next" href="{CATEGORY}?page=2">
            <aside><a href="/resources/ase-tool.17/">Featured</a></aside>{}{}{}{}"#,
            row("asa-official-plugins.4", "asa-server-api.31", ""),
            row("asa-free-plugins.5", "tools.80", ""),
            row("asa-paid-plugins.6", "tools-pro.81", "$12.99"),
            row("asa-other-software.7", "desktop.82", "")
        );
        let (items, next) = parse_page(&html).unwrap();
        assert_eq!(next.unwrap().query(), Some("page=2"));
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "Tools & Kits");
        assert!(!items[0].paid);
        assert_eq!(items[0].latest_version, "v1.10");
        assert!(items[1].paid);
        assert_eq!(items[1].price, "$12.99");
        assert!(parse_page("<h1>Login required</h1>").is_err());
        assert!(resource_url("https://example.org/resources/test.1/").is_none());
    }
}
