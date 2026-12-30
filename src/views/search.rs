//! 全局接口搜索（`myhope-search`）：输入关键词做 AND 过滤，命中高亮。
//!
//! 对应旧插件 `EndpointSearchPopup.kt`：搜索选项（仅限模块/大小写/拆词 AND/忽略词序）、
//! 每批 300 条 + 加载更多、回车/双击 `open_location`、Alt+A 历史回溯（上限 20）。
//! 过滤与高亮都是纯函数（拆词用非字母数字分隔，与原型 `[^\p{L}\p{N}]+` 一致），
//! native 下单测覆盖。

use serde::Serialize;

use crate::spring::parser::{ControllerGroup, SpringEndpoint};
use crate::views::data::ScanResult;

/// 每次渲染/追加的结果条数上限。
pub const SEARCH_PAGE_SIZE: usize = 300;

/// 搜索历史容量上限。
pub const HISTORY_LIMIT: usize = 20;

/// 一条搜索结果。
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    /// 端点内存键（与面板行一致）。
    pub key: String,
    pub http_method: String,
    pub full_path: String,
    /// 首行展示的 HTML（方法 + 路径 + 灰色尾注，已转义 + 高亮）。
    pub line_html: String,
    /// 第二行：描述或 Controller 类名（已转义 + 高亮）。
    pub sub_html: String,
}

/// 搜索选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub word_match: bool,
    pub ignore_order: bool,
    pub module_name: Option<String>,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            case_sensitive: false,
            word_match: false,
            ignore_order: true,
            module_name: None,
        }
    }
}

/// 按非字母数字拆词（与原 `splitSearchTerms` 一致），拆不出词时返回空。
pub fn split_terms(query: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut current = String::new();
    for ch in query.chars() {
        if ch.is_alphanumeric() {
            current.push(ch);
        } else if !current.is_empty() {
            terms.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        terms.push(current);
    }
    terms
}

/// 构建可检索文本（原 `buildSearchText`）：方法名、HTTP 方法、完整/相对路径、
/// Controller 类名、描述、apiTag、所有参数名。
pub fn build_search_text(group: &ControllerGroup, endpoint: &SpringEndpoint) -> String {
    let mut out = String::new();
    out.push_str(&endpoint.method_name);
    out.push(' ');
    out.push_str(endpoint.http_method.as_str());
    out.push(' ');
    out.push_str(&endpoint.full_path);
    out.push(' ');
    out.push_str(&endpoint.path);
    out.push(' ');
    out.push_str(&group.controller_class_name);
    out.push(' ');
    if let Some(d) = &endpoint.description {
        out.push_str(d);
        out.push(' ');
    }
    if let Some(tag) = &group.api_tag {
        out.push_str(tag);
        out.push(' ');
    }
    for p in &endpoint.parameters {
        out.push_str(&p.name);
        out.push(' ');
    }
    out
}

/// 判断文本是否命中查询词表（AND 语义）。
///
/// `ignore_order=true`：各词独立出现即可；`false`：词按列表顺序贪心出现
/// （第 k+1 个词从第 k 个词命中位置之后查找）。空词表不命中。
pub fn match_query(text: &str, query: &str, options: &SearchOptions) -> bool {
    let raw = query.trim();
    if raw.is_empty() {
        return false;
    }
    let terms = if options.word_match {
        split_terms(raw)
    } else {
        vec![raw.to_string()]
    };
    let hay = if options.case_sensitive {
        text.to_string()
    } else {
        text.to_lowercase()
    };
    let needles: Vec<String> = if options.case_sensitive {
        terms
    } else {
        terms.iter().map(|t| t.to_lowercase()).collect()
    };
    if needles.is_empty() {
        return false;
    }
    if options.ignore_order {
        needles.iter().all(|n| hay.contains(n))
    } else {
        let mut from = 0usize;
        for needle in &needles {
            match hay[from..].find(needle) {
                Some(rel) => from += rel + needle.len(),
                None => return false,
            }
        }
        true
    }
}

/// HTTP 方法展示色。
pub fn http_method_color(method: &str) -> &'static str {
    match method {
        "GET" => "#2e7d32",
        "POST" => "#1565c0",
        "PUT" => "#ef6c00",
        "DELETE" => "#c62828",
        _ => "#616161",
    }
}

/// HTML 转义（最小集合，与原 `htmlEscape` 一致）。
pub fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// 对 `text` 高亮词表 `terms` 的命中片段，返回可嵌入 `<html>` 的安全片段。
///
/// 语义与 [`match_query`] 一致：`ignore_order=true` 高亮所有词的全部出现位置；
/// `false` 只高亮顺序贪心扫描到的命中。重叠区间先合并再着色，避免嵌套 span。
pub fn highlight_html(text: &str, terms: &[String], options: &SearchOptions) -> String {
    let terms: Vec<String> = terms
        .iter()
        .filter(|t| !t.is_empty())
        .cloned()
        .collect();
    if terms.is_empty() {
        return html_escape(text);
    }
    let hay = if options.case_sensitive { text.to_string() } else { text.to_lowercase() };
    let needles: Vec<String> = if options.case_sensitive {
        terms.clone()
    } else {
        terms.iter().map(|t| t.to_lowercase()).collect()
    };

    // 收集命中区间（start..end，UTF-8 字节下标）
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    if options.ignore_order {
        for needle in &needles {
            let mut from = 0usize;
            while let Some(rel) = hay[from..].find(needle) {
                let start = from + rel;
                ranges.push((start, start + needle.len()));
                from = start + needle.len();
            }
        }
    } else {
        let mut from = 0usize;
        for needle in &needles {
            match hay[from..].find(needle) {
                Some(rel) => {
                    let start = from + rel;
                    ranges.push((start, start + needle.len()));
                    from = start + needle.len();
                }
                None => continue,
            }
        }
    }

    if ranges.is_empty() {
        return html_escape(text);
    }

    ranges.sort_by_key(|r| r.0);
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.0 <= last.1 => last.1 = last.1.max(range.1),
            _ => merged.push(range),
        }
    }

    let mut parts = String::new();
    let mut pos = 0usize;
    for (start, end) in merged {
        parts.push_str(&html_escape(&text[pos..start]));
        parts.push_str("<mark>");
        parts.push_str(&html_escape(&text[start..end]));
        parts.push_str("</mark>");
        pos = end;
    }
    parts.push_str(&html_escape(&text[pos..]));
    parts
}

/// 对 Controller 全限定名做包名简写（`com.woshishui.green.AController` → `c.w.g.AController`）。
/// 简写后变长或过短时保留完整名。
pub fn abbreviate_controller_name(qualified_name: &str) -> String {
    let Some(last_dot) = qualified_name.rfind('.') else {
        return qualified_name.to_string();
    };
    if last_dot <= 0 {
        return qualified_name.to_string();
    }
    let pkg = &qualified_name[..last_dot];
    let cls = &qualified_name[last_dot + 1..];
    let abbr: Vec<String> = pkg
        .split('.')
        .filter(|s| !s.is_empty())
        .map(|seg| {
            let mut chars = seg.chars();
            chars.next().map(|c| c.to_string()).unwrap_or_default()
        })
        .collect();
    let candidate = format!("{}.{cls}", abbr.join("."));
    if candidate.len() < qualified_name.len() {
        candidate
    } else {
        qualified_name.to_string()
    }
}

/// 执行一次搜索过滤，返回按扫描顺序的结果（已分页由调用方截取）。
pub fn search_scan(scan: &ScanResult, query: &str, options: &SearchOptions) -> Vec<SearchHit> {
    let raw = query.trim();
    if raw.is_empty() {
        return Vec::new();
    }
    let terms = if options.word_match {
        split_terms(raw)    } else {
        vec![raw.to_string()]
    };
    let mut hits = Vec::new();
    for group in &scan.groups {
        if let Some(module) = &options.module_name {
            if &group.module_name != module {
                continue;
            }
        }
        for endpoint in &group.endpoints {
            let text = build_search_text(group, endpoint);
            if !match_query(&text, raw, options) {
                continue;
            }
            hits.push(build_hit(group, endpoint, &terms, options));
        }
    }
    hits
}

/// 空查询的初始建议：返回全部端点（无高亮）。双 Shift 式搜索打开即可浏览全部接口。
pub fn initial_suggestions(scan: &ScanResult) -> Vec<SearchHit> {
    let options = SearchOptions::default();
    let mut hits = Vec::new();
    for group in &scan.groups {
        for endpoint in &group.endpoints {
            hits.push(build_hit(group, endpoint, &[], &options));
        }
    }
    hits
}

fn build_hit(
    group: &ControllerGroup,
    endpoint: &SpringEndpoint,
    terms: &[String],
    options: &SearchOptions,
) -> SearchHit {
    let display_class = abbreviate_controller_name(&group.controller_qualified_name);
    let tail = format!("（{}#{}）· in Module {}", display_class, endpoint.method_name, group.module_name);
    let color = http_method_color(endpoint.http_method.as_str());
    let method_html = highlight_html(endpoint.http_method.as_str(), terms, options);
    let path_html = highlight_html(&endpoint.full_path, terms, options);
    let tail_html = highlight_html(&tail, terms, options);
    let line_html = format!(
        "<b><font color=\"{color}\">{method_html}</font></b>&nbsp;&nbsp;{path_html}&nbsp;&nbsp;<font color='#8a8a8a'>{tail_html}</font>"
    );
    let sub = endpoint
        .description
        .clone()
        .or_else(|| Some(group.controller_class_name.clone()))
        .unwrap_or_default();
    let sub_html = highlight_html(&sub, terms, options);
    SearchHit {
        key: crate::views::panel::endpoint_key(group, endpoint),
        http_method: endpoint.http_method.as_str().to_string(),
        full_path: endpoint.full_path.clone(),
        line_html,
        sub_html,
    }
}

/// 记录一次查询到历史（去重置顶、上限 [HISTORY_LIMIT]）。
pub fn record_history(history: &mut Vec<String>, query: &str) {
    let q = query.trim().to_string();
    if q.is_empty() {
        return;
    }
    if let Some(pos) = history.iter().position(|h| h == &q) {
        history.remove(pos);
    }
    history.insert(0, q);
    history.truncate(HISTORY_LIMIT);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::data::{ScannedSource, assemble};

    fn sample_scan() -> ScanResult {
        let sources = vec![ScannedSource {
            path: "/p/web/src/main/java/com/example/api/UserController.java".into(),
            text: r#"
package com.example.api;
import org.springframework.web.bind.annotation.*;
@RestController
@RequestMapping("/api/users")
public class UserController {
    @ApiOperation("用户列表")
    @GetMapping("/list")
    public String list(@RequestParam("page") Integer page) { return null; }
    @PostMapping("/create")
    public String create(@RequestBody CreateUserRequest req) { return null; }
}
"#
            .into(),
        }];
        assemble(&sources, &["/p/web".to_string()], "p")
    }

    #[test]
    fn splits_terms_on_non_alphanumeric() {
        assert_eq!(split_terms("api/order list"), vec!["api", "order", "list"]);
        assert_eq!(split_terms("  a;;b..c  "), vec!["a", "b", "c"]);
        assert_eq!(split_terms("!!!"), Vec::<String>::new());
    }

    #[test]
    fn match_query_and_semantics() {
        let text = "get /api/users/list list UserController 用户列表 page";
        let default = SearchOptions::default();
        assert!(match_query(text, "users", &default));
        assert!(match_query(text, "USER", &default), "默认忽略大小写");
        let case = SearchOptions { case_sensitive: true, ..default };
        assert!(!match_query(text, "USER", &case));
        assert!(match_query(text, "user", &case));

        // 拆词 AND
        let words = SearchOptions { word_match: true, ..Default::default() };
        assert!(match_query(text, "api/list", &words));
        assert!(!match_query(text, "api/nope", &words));

        // 忽略词序
        let ordered = SearchOptions { word_match: true, ignore_order: false, ..Default::default() };
        // text 中 "list" 出现在 "users" 之前
        assert!(match_query(text, "users list", &ordered));
        assert!(!match_query(text, "list users", &ordered));
        let unordered = SearchOptions { word_match: true, ignore_order: true, ..Default::default() };
        assert!(match_query(text, "list users", &unordered));
    }

    #[test]
    fn highlight_merges_overlapping_and_escapes() {
        let options = SearchOptions::default();
        let terms = vec!["list".to_string(), "li".to_string()];
        let html = highlight_html("list & <b>", &terms, &options);
        assert_eq!(html, "<mark>list</mark> &amp; &lt;b&gt;");
        // 顺序敏感且不重叠时各命中一个片段
        let ordered = SearchOptions { case_sensitive: false, ignore_order: false, ..Default::default() };
        let html = highlight_html("aab", &vec!["aa".into(), "ab".into()], &ordered);
        assert_eq!(html, "<mark>aa</mark>b");
    }

    #[test]
    fn highlights_non_ascii_and_ordered_greedy() {
        let options = SearchOptions { case_sensitive: false, ignore_order: false, ..Default::default() };
        let html = highlight_html("用户列表接口", &["用户".into(), "接口".into()], &options);
        assert_eq!(html, "<mark>用户</mark>列表<mark>接口</mark>");
    }

    #[test]
    fn abbreviates_controller_names() {
        assert_eq!(
            abbreviate_controller_name("com.woshishui.green.AController"),
            "c.w.g.AController"
        );
        assert_eq!(abbreviate_controller_name("AController"), "AController");
        // 任何可缩短的包都缩短；短于被缩写名的场景才会被保留
        assert_eq!(abbreviate_controller_name("com.x.Y"), "c.x.Y");
    }

    #[test]
    fn searches_and_limits_by_module() {
        let scan = sample_scan();
        let all = search_scan(&scan, "list", &SearchOptions::default());
        assert_eq!(all.len(), 1);
        assert!(all[0].line_html.contains("GET"));
        // 命中词被 <mark> 高亮，路径片段仍在
        assert!(all[0].line_html.contains("/api/users/"));
        assert!(all[0].line_html.contains("<mark>list</mark>"));
        assert!(all[0].line_html.contains("UserController"));

        let module = SearchOptions { module_name: Some("other".into()), ..Default::default() };
        assert!(search_scan(&scan, "list", &module).is_empty());

        // 多词 AND（"create" 命中方法名、路径；"POST" 命中 HTTP 方法）
        let words = SearchOptions { word_match: true, ..Default::default() };
        let hits = search_scan(&scan, "create POST", &words);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].http_method == "POST");
    }

    #[test]
    fn history_dedupes_and_caps() {
        let mut history = Vec::new();
        record_history(&mut history, "  users ");
        record_history(&mut history, "orders");
        record_history(&mut history, "users");
        assert_eq!(history, vec!["users".to_string(), "orders".to_string()]);
        record_history(&mut history, "");
        assert_eq!(history.len(), 2);
        for i in 0..30 {
            record_history(&mut history, &format!("q{i}"));
        }
        assert_eq!(history.len(), HISTORY_LIMIT);
        assert_eq!(history[0], "q29");
    }
}
