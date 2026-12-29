//! 编辑上下文右键动作（对应原插件 `action/` 包）。
//!
//! 纯逻辑部分（端点提取、端口解析、URL/curl 构造、Copy to JSON）与 IDE 无关，
//! 输入为「光标所在 Java 方法所在文件的内容 + resources 配置文件」，输出为复制文本，
//! native 下可全量单测；wasm 侧由命令处理器从 `host` 读取文件后调用。

pub mod endpoint_url;
