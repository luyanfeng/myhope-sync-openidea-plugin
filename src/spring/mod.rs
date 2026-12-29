//! Java Controller 解析层（替代原插件 `psi/` 包）。
//!
//! - [scanner]：轻量 Java 源码扫描器（PSI 替代）
//! - [parser]：组装层（Spring 端点解析、@RequestBody JSON 骨架/模板、跨文件类型索引）

pub mod parser;
pub mod scanner;
