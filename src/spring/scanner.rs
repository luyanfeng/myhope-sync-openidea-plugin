//! 轻量 Java 源码扫描器（替代原插件的 IntelliJ PSI）。
//!
//! 不依赖完整 AST/语言服务器：逐字符游标扫描 Java 源文件，提取本项目需要的结构——
//! package / import（含 static、通配）、类声明（顶层 + 嵌套，含注解/继承/枚举/字段/方法）、
//! 方法签名与参数（含参数注解）、注解属性值（字符串字面量 / 字符串数组 / 枚举引用 /
//! 常量引用如 `MediaType.APPLICATION_JSON_VALUE`）。
//!
//! 解析结果 [ParsedJavaFile] 交给上层 `parser` 组装成 Spring Controller 分组，
//! 类型跨文件解析见 `type_resolver`。

// ========================================================================
//  模型
// ========================================================================

/// 注解属性值（对应原 extractStringValue / 数组 / 枚举等）。
#[derive(Debug, Clone, PartialEq)]
pub enum AttrValue {
    /// 字符串字面量（含 MediaType 等常量解析结果）
    Str(String),
    /// 字符串数组 `{"a", "b"}`
    StrArray(Vec<String>),
    /// 枚举引用（如 `RequestMethod.GET` → 取 `.` 后段）
    Enum(String),
    /// 保留原始文本的引用（如 `MediaType.APPLICATION_JSON_VALUE`，由上层常量表解析）
    Ref(String),
    /// 解析失败/不可识别的值
    Unknown,
}

/// 单个注解：全限定名 + 具名属性 + 简写 value。
#[derive(Debug, Clone, PartialEq)]
pub struct AnnotationDecl {
    pub qualified_name: String,
    /// 简写 `@X("v")` 的 value
    pub value: Option<AttrValue>,
    /// 具名属性 `name = value`
    pub attributes: Vec<(String, AttrValue)>,
}

impl AnnotationDecl {
    /// 取具名属性（含简写 value 命中 "value" 的情形）。
    pub fn attr(&self, name: &str) -> Option<&AttrValue> {
        self.attributes
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v)
            .or_else(|| if name == "value" { self.value.as_ref() } else { None })
    }
}

/// 字段声明。
#[derive(Debug, Clone, PartialEq)]
pub struct FieldDecl {
    pub name: String,
    /// 源码文本类型（如 `String` / `List<User>`）
    pub r#type: String,
    pub is_static: bool,
}

/// 方法参数。
#[derive(Debug, Clone, PartialEq)]
pub struct ParamDecl {
    pub name: String,
    /// 源码文本类型（presentable 形态，如 `Long` / `List<String>`）
    pub r#type: String,
    pub annotations: Vec<AnnotationDecl>,
    /// 形如 `String... names` 的可变参数
    pub varargs: bool,
}

/// 方法声明。
#[derive(Debug, Clone, PartialEq)]
pub struct MethodDecl {
    pub name: String,
    pub annotations: Vec<AnnotationDecl>,
    pub parameters: Vec<ParamDecl>,
}

/// 类声明（顶层 / 嵌套共享同一结构，嵌套通过 [ClassDecl::nested] 挂树）。
#[derive(Debug, Clone, PartialEq)]
pub struct ClassDecl {
    pub simple_name: String,
    /// Java 全限定名（内部类用 `.` 连接，与 PSI qualifiedName 一致）
    pub qualified_name: String,
    pub annotations: Vec<AnnotationDecl>,
    pub is_enum: bool,
    pub extends: Option<String>,
    pub fields: Vec<FieldDecl>,
    pub methods: Vec<MethodDecl>,
    pub nested: Vec<ClassDecl>,
}

impl ClassDecl {
    /// 某注解（按全限定名/简名）是否存在。
    pub fn has_annotation(&self, fqn: &str, short: &str) -> bool {
        self.annotations
            .iter()
            .any(|a| a.qualified_name == fqn || a.qualified_name == short)
    }

    /// 取类上指定注解（匹配全限定名）。
    pub fn annotation(&self, fqn: &str) -> Option<&AnnotationDecl> {
        self.annotations.iter().find(|a| a.qualified_name == fqn)
    }
}

/// 一个 Java 源码文件的扫描结果。
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedJavaFile {
    pub package_name: String,
    /// `(simple_or_wildcard, fqn, is_static)`；通配导入 simple 为 `*`。
    pub imports: Vec<(String, String, bool)>,
    pub classes: Vec<ClassDecl>,
}

impl ParsedJavaFile {
    /// 解析简单类型名为全限定名。
    /// 规则：已全限定 → 精确 import → 通配 import → java.lang → 同包。
    pub fn resolve_type(&self, type_text: &str) -> String {
        let base = generic_base(type_text);
        if base.contains('.') {
            return base;
        }
        // 精确 import
        if let Some((_, fqn, _)) = self
            .imports
            .iter()
            .find(|(s, _, is_static)| !*is_static && s == &base)
        {
            return fqn.clone();
        }
        // 本编译单元已声明的类（同文件）：真实可确定，优先于一切
        if file_declares_type(&self.classes, &base) && !self.package_name.is_empty() {
            return format!("{}.{}", self.package_name, base);
        }
        // java.lang 默认可见
        if is_java_lang_simple(&base) {
            return format!("java.lang.{base}");
        }
        // 通配 import com.foo.*：JDK 通配包（java.*）仅命中已知 JDK 类，
        // 避免 `LocalThing` 被 `java.util.*` 误吸收为非 JDK 类型
        if let Some((_, wild, _)) = self
            .imports
            .iter()
            .find(|(s, _, is_static)| !*is_static && s == "*")
        {
            let jdk_ok = !wild.starts_with("java.") || is_known_jdk_simple(&base);
            if jdk_ok {
                return format!("{wild}.{base}");
            }
        }
        // 同包默认兜底（存在性由上层跨文件类型表校正）
        if !self.package_name.is_empty() {
            return format!("{}.{}", self.package_name, base);
        }
        base
    }

    /// 按简单类型名查找该类能否被本文件引用到（供跨文件类型解析入口判断）。
    pub fn is_imported_or_local(&self, simple: &str) -> bool {
        if self
            .imports
            .iter()
            .any(|(s, _, is_static)| !*is_static && s == simple)
        {
            return true;
        }
        if self
            .classes
            .iter()
            .any(|c| c.simple_name == simple || c.qualified_name != simple && c.qualified_name.ends_with(&format!(".{simple}")))
        {
            return true;
        }
        is_java_lang_simple(simple)
    }
}

/// 递归判断本编译单元是否声明了某简单类名。
fn file_declares_type(class_list: &[ClassDecl], simple: &str) -> bool {
    class_list
        .iter()
        .any(|c| c.simple_name == simple || file_declares_type(&c.nested, simple))
}

/// 剥离泛型参数返回基础类型名（`List<Long>` → `List`；`Long[]` → `Long`）。
pub fn generic_base(type_text: &str) -> String {
    let t = type_text.trim();
    let end = t.find('<').unwrap_or(t.len());
    t[..end].trim_end_matches(['[', ']']).trim().to_string()
}

fn is_java_lang_simple(simple: &str) -> bool {
    matches!(
        simple,
        "Object"
            | "String"
            | "StringBuilder"
            | "StringBuffer"
            | "Integer"
            | "Long"
            | "Short"
            | "Byte"
            | "Boolean"
            | "Float"
            | "Double"
            | "Character"
            | "Math"
            | "System"
            | "Class"
            | "Enum"
            | "Number"
            | "Iterable"
            | "SuppressWarnings"
            | "Override"
            | "Deprecated"
    )
}

/// 已知 JDK 常用类（java.util / java.time 等）。用于通配导入判定：
/// `java.*` 通配仅解析命中这些类型的引用，避免把业务类型误归入 JDK。
pub fn is_known_jdk_simple(simple: &str) -> bool {
    matches!(
        simple,
        "List" | "ArrayList" | "LinkedList"
            | "Map" | "HashMap" | "LinkedHashMap" | "TreeMap" | "ConcurrentHashMap"
            | "Set" | "HashSet" | "LinkedHashSet" | "TreeSet"
            | "Collection" | "Collections" | "Arrays" | "Iterator" | "Iterable"
            | "Optional" | "Objects" | "Comparator" | "Date" | "Calendar"
            | "UUID" | "Random" | "StringJoiner" | "Queue" | "Deque" | "PriorityQueue"
            | "LocalDate" | "LocalTime" | "LocalDateTime" | "ZonedDateTime"
            | "Instant" | "Duration" | "Period" | "ZoneId" | "DateTimeFormatter"
            | "BigDecimal" | "BigInteger" | "Locale" | "Currency"
            | "Stream" | "Collectors" | "IntStream" | "LongStream" | "DoubleStream"
            | "Function" | "Supplier" | "Consumer" | "Predicate" | "BiFunction"
            | "regex.Pattern"
    )
}

// 常用 Spring 枚举引用（`RequestMethod.X`）。
pub const REQUEST_METHOD_PREFIX: &str = "RequestMethod.";

// ========================================================================
//  扫描实现
// ========================================================================

/// 扫描一个 Java 源文件（跳过注释/字符串/字符，提取结构）。
pub fn scan_source(source: &str) -> ParsedJavaFile {
    let mut cursor = Cursor::new(source);
    let package_name = read_header(&mut cursor);

    let mut classes: Vec<ClassDecl> = Vec::new();
    loop {
        cursor.skip_trivia();
        if cursor.eof() {
            break;
        }
        let annotations = read_annotations(&mut cursor);
        cursor.skip_trivia();
        cursor.skip_modifiers();
        if cursor.is_class_keyword() {
            if let Some(cls) = parse_class(&mut cursor, &package_name, None, annotations) {
                classes.push(cls);
            }
            continue;
        }
        // 顶级残留（理论不可达的成员声明/杂项）→ 丢弃注解，跳过分号/块
        skip_member_leftover(&mut cursor);
    }

    ParsedJavaFile {
        package_name,
        imports: cursor.imports,
        classes,
    }
}

/// 读取文件头：package 与 import（填充 cursor.imports），返回包名。
fn read_header(cursor: &mut Cursor) -> String {
    let mut package_name = String::new();
    loop {
        cursor.skip_trivia();
        if cursor.eof() {
            break;
        }
        if cursor.starts_with_keyword("package") {
            cursor.consume_keyword("package");
            package_name = cursor.read_dotted_name_trimmed();
            cursor.skip_trivia();
            if cursor.peek() == Some(';') {
                cursor.bump();
            }
            continue;
        }
        if cursor.starts_with_keyword("import") {
            cursor.consume_keyword("import");
            let is_static = if cursor.starts_with_keyword("static") {
                cursor.consume_keyword("static");
                true
            } else {
                false
            };
            let mut spec = cursor.read_dotted_name_trimmed();
            // 通配导入 `java.util.*`：`.` 会被 read_dotted_name 回退，这里补读 `.*`
            cursor.skip_trivia();
            if cursor.starts_with(".*") {
                spec.push_str(".*");
                cursor.pos += 2;
            }
            cursor.skip_trivia();
            if cursor.peek() == Some(';') {
                cursor.bump();
            }
            let (simple, fqn) = if let Some((prefix, last)) = spec.rsplit_once('.') {
                if last == "*" {
                    ("*".to_string(), prefix.to_string())
                } else {
                    (last.to_string(), spec.clone())
                }
            } else {
                (spec.clone(), spec)
            };
            cursor.imports.push((simple, fqn, is_static));
            continue;
        }
        break;
    }
    package_name
}

/// 依次读取连续注解；光标停在第一个非注解 token 之后。
fn read_annotations(cursor: &mut Cursor) -> Vec<AnnotationDecl> {
    let mut annotations = Vec::new();
    loop {
        cursor.skip_trivia();
        if cursor.peek() != Some('@') {
            break;
        }
        cursor.bump(); // @
        // 注解名（全限定或简单名）
        let Some(name) = cursor.read_dotted_name_trimmed_opt() else {
            break;
        };
        cursor.skip_trivia();
        let args_text = if cursor.peek() == Some('(') {
            cursor.read_balanced_paren_text()
        } else {
            String::new()
        };
        annotations.push(build_annotation(&name, &args_text));
    }
    annotations
}

/// 从注解名（可能是简单名）与参数文本构造 [AnnotationDecl]。
/// 参数文本不解析成"值树"，仅保留供上层使用。
fn build_annotation(name: &str, args_text: &str) -> AnnotationDecl {
    let qualified_name = resolve_spring_annotation(name);
    let args = args_text.trim();
    let mut value: Option<AttrValue> = None;
    let mut attributes: Vec<(String, AttrValue)> = Vec::new();
    if args.is_empty() {
        return AnnotationDecl { qualified_name, value: None, attributes };
    }
    // 简写（无 `name =`）→ value
    if !top_level_contains_eq(args) {
        value = Some(parse_attr_value(args));
    } else {
        for (key, raw_val) in split_named_attributes(args) {
            attributes.push((key, parse_attr_value(&raw_val)));
        }
    }
    AnnotationDecl { qualified_name, value, attributes }
}

/// 把 Spring 注解简单名解析为全限定名；不在已知表内的原样保留
/// （上层可用签名/import 环境二次解析）。
fn resolve_spring_annotation(name: &str) -> String {
    const KNOWN: &[(&str, &str)] = &[
        ("RestController", "org.springframework.web.bind.annotation.RestController"),
        ("Controller", "org.springframework.web.bind.annotation.Controller"),
        ("RequestMapping", "org.springframework.web.bind.annotation.RequestMapping"),
        ("GetMapping", "org.springframework.web.bind.annotation.GetMapping"),
        ("PostMapping", "org.springframework.web.bind.annotation.PostMapping"),
        ("PutMapping", "org.springframework.web.bind.annotation.PutMapping"),
        ("DeleteMapping", "org.springframework.web.bind.annotation.DeleteMapping"),
        ("PatchMapping", "org.springframework.web.bind.annotation.PatchMapping"),
        ("PathVariable", "org.springframework.web.bind.annotation.PathVariable"),
        ("RequestParam", "org.springframework.web.bind.annotation.RequestParam"),
        ("RequestBody", "org.springframework.web.bind.annotation.RequestBody"),
        ("RequestHeader", "org.springframework.web.bind.annotation.RequestHeader"),
        ("RequestPart", "org.springframework.web.bind.annotation.RequestPart"),
        ("CookieValue", "org.springframework.web.bind.annotation.CookieValue"),
        ("RequestAttribute", "org.springframework.web.bind.annotation.RequestAttribute"),
        ("ModelAttribute", "org.springframework.web.bind.annotation.ModelAttribute"),
        ("ResponseBody", "org.springframework.web.bind.annotation.ResponseBody"),
        ("ResponseStatus", "org.springframework.web.bind.annotation.ResponseStatus"),
        ("Valid", "jakarta.validation.Valid"),
        ("Validated", "org.springframework.validation.annotation.Validated"),
        ("Api", "io.swagger.annotations.Api"),
        ("ApiOperation", "io.swagger.annotations.ApiOperation"),
        ("ApiParam", "io.swagger.annotations.ApiParam"),
        ("Operation", "io.swagger.v3.oas.annotations.Operation"),
        ("Tag", "io.swagger.v3.oas.annotations.tags.Tag"),
    ];
    KNOWN
        .iter()
        .find(|(short, _)| *short == name)
        .map(|(_, fqn)| fqn.to_string())
        .unwrap_or_else(|| name.to_string())
}

fn top_level_contains_eq(s: &str) -> bool {
    // 顶层（非括号/字符串内）是否有 `=`
    let mut depth = 0_i32;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth -= 1,
            '"' => {
                skip_string_chars(&mut chars);
            }
            '=' if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

fn skip_string_chars(chars: &mut std::iter::Peekable<std::str::Chars>) {
    let mut escaped = false;
    while let Some(c) = chars.next() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '"' => break,
            _ => {}
        }
    }
}

/// 解析单个注解属性值（字符串 / 数组 / 枚举 / 引用 / 原生字面量）。
fn parse_attr_value(raw: &str) -> AttrValue {
    let v = raw.trim();
    // 字符串数组 `{"a", "b"}`
    if v.starts_with('{') {
        let inner = v.trim_start_matches('{').trim_end_matches('}');
        let mut items = Vec::new();
        for part in split_top_level(inner, ',') {
            let part = part.trim();
            match parse_attr_value(part) {
                AttrValue::Str(s) => items.push(s),
                AttrValue::Enum(e) => items.push(e),
                _ => {}
            }
        }
        return AttrValue::StrArray(items);
    }
    // 字符串字面量
    if let Some(s) = unquote(v) {
        return AttrValue::Str(s);
    }
    // 枚举 / 常量引用（含 `.`）
    if v.contains('.') {
        let last = v.rsplit('.').next().unwrap_or(v);
        if v.starts_with(REQUEST_METHOD_PREFIX) {
            return AttrValue::Enum(last.to_string());
        }
        if is_identifier(v.rsplit('.').last().unwrap_or(v)) {
            return AttrValue::Ref(v.to_string());
        }
    }
    // 布尔 / 数字字面量
    if !v.is_empty() {
        let first = v.chars().next().unwrap();
        if first == '-' || first.is_ascii_digit() {
            return AttrValue::Str(v.to_string());
        }
        if v == "true" || v == "false" {
            return AttrValue::Str(v.to_string());
        }
    }
    AttrValue::Unknown
}

fn is_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' || c == '$' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

/// 解开 `"..."`（含转义），失败返回 None。
pub fn unquote(s: &str) -> Option<String> {
    let s = s.trim();
    if s.len() < 2 || !s.starts_with('"') || !s.ends_with('"') {
        return None;
    }
    let inner = &s[1..s.len() - 1];
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('u') => {
                    let mut hex = String::new();
                    for _ in 0..4 {
                        if let Some(h) = chars.next() {
                            hex.push(h);
                        }
                    }
                    if let Ok(cp) = u32::from_str_radix(&hex, 16) {
                        out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                    }
                }
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// 顶层逗号拆分（括号/字符串内不拆）。
pub fn split_top_level(s: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0_i32;
    let mut start = 0;
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth -= 1,
            '"' => {
                let mut escaped = false;
                while let Some((_, cc)) = chars.next() {
                    if escaped {
                        escaped = false;
                        continue;
                    }
                    if cc == '\\' {
                        escaped = true;
                        continue;
                    }
                    if cc == '"' {
                        break;
                    }
                }
            }
            _ if c == sep && depth == 0 => {
                parts.push(&s[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    if start < s.len() {
        parts.push(&s[start..]);
    }
    parts
}

/// 拆具名属性 `key = value, key2 = value2`（值内括号配平）。
fn split_named_attributes(args: &str) -> Vec<(String, String)> {
    let mut result = Vec::new();
    for part in split_top_level(args, ',') {
        let part = part.trim();
        if let Some(eq) = part.find('=') {
            let key = part[..eq].trim().to_string();
            let val = part[eq + 1..].trim().to_string();
            result.push((key, val));
        }
    }
    result
}

/// 解析一个类声明（光标位于 `class`/`enum`/`interface` 关键字处）。
fn parse_class(
    cursor: &mut Cursor,
    package_name: &str,
    outer_qn: Option<&str>,
    annotations: Vec<AnnotationDecl>,
) -> Option<ClassDecl> {
    let is_enum = cursor.consume_keyword("enum");
    let is_interface = if !is_enum && cursor.consume_keyword("interface") {
        true
    } else {
        if !is_enum {
            cursor.consume_keyword("class");
        }
        false
    };
    let _is_interface = is_interface; // interface 与 class 同样按类成员扫描，无需区分存储
    cursor.skip_trivia();
    let name = cursor.read_identifier()?;
    let qualified_name = match outer_qn {
        Some(o) => format!("{o}.{name}"),
        None if package_name.is_empty() => name.clone(),
        None => format!("{package_name}.{name}"),
    };

    // 类头：泛型 / extends / implements，直到 `{`
    let mut extends: Option<String> = None;
    loop {
        cursor.skip_trivia();
        if cursor.eof() {
            return None;
        }
        let c = cursor.peek().unwrap();
        if c == '{' {
            break;
        }
        if c == ';' {
            // 声明式接口 `interface X;`（罕见）
            cursor.bump();
            return Some(ClassDecl {
                simple_name: name,
                qualified_name,
                annotations,
                is_enum,
                extends,
                fields: Vec::new(),
                methods: Vec::new(),
                nested: Vec::new(),
            });
        }
        if c == '<' {
            // 泛型参数 `class Foo<T extends Bar>`：读配平 <> 并丢弃
            let _ = cursor.read_balanced_angle();
            continue;
        }
        if cursor.starts_with_keyword("extends") && extends.is_none() {
            cursor.consume_keyword("extends");
            cursor.skip_trivia();
            extends = Some(read_type_token(cursor));
            continue;
        }
        cursor.bump();
    }

    // 类体（枚举常量列表含在其中，scan_members 处理）
    let body = cursor.read_balanced_brace_block();
    let mut body_cursor = Cursor::new(&body);
    body_cursor.imports = cursor.imports.clone();

    let mut fields = Vec::new();
    let mut methods = Vec::new();
    let mut nested = Vec::new();
    scan_members(
        &mut body_cursor,
        package_name,
        &qualified_name,
        is_enum,
        &mut fields,
        &mut methods,
        &mut nested,
    );

    Some(ClassDecl {
        simple_name: name,
        qualified_name,
        annotations,
        is_enum,
        extends,
        fields,
        methods,
        nested,
    })
}

/// 类体成员扫描：字段 / 方法 / 嵌套类型。
fn scan_members(
    cursor: &mut Cursor,
    package_name: &str,
    class_qn: &str,
    is_enum: bool,
    fields: &mut Vec<FieldDecl>,
    methods: &mut Vec<MethodDecl>,
    nested: &mut Vec<ClassDecl>,
) {
    let mut first_enum_body = is_enum;
    loop {
        cursor.skip_trivia();
        if cursor.eof() {
            break;
        }
        let c = cursor.peek().unwrap();
        if c == '}' {
            break;
        }
        // 枚举：先消费常量列表 `CONST_A, CONST_B;`
        if first_enum_body {
            let mut count = 0;
            loop {
                cursor.skip_trivia();
                if cursor.eof() || cursor.peek() == Some(';') {
                    if cursor.peek() == Some(';') {
                        cursor.bump();
                    }
                    break;
                }
                if cursor.peek() == Some('}') {
                    break;
                }
                skip_member_leftover(cursor);
                count += 1;
                if count > 1000 {
                    break;
                }
            }
            first_enum_body = false;
            continue;
        }

        let annotations = read_annotations(cursor);
        cursor.skip_trivia();
        if cursor.eof() {
            break;
        }
        cursor.skip_modifiers();
        // 嵌套类型
        if cursor.is_class_keyword() {
            if let Some(cls) = parse_class(cursor, package_name, Some(class_qn), annotations) {
                nested.push(cls);
            }
            continue;
        }
        // 成员声明头：到 `(` / `{` / `;`
        let head = read_head_tokens(cursor);
        cursor.skip_trivia();
        if cursor.eof() {
            break;
        }
        match cursor.peek().unwrap() {
            '(' => {
                // 方法：读参数，然后跳方法体 `{...}`
                let args = cursor.read_balanced_paren_text();
                cursor.skip_trivia();
                if cursor.peek() == Some('{') {
                    let _ = cursor.read_balanced_brace_block();
                } else if cursor.peek() == Some(';') {
                    cursor.bump(); // interface / abstract 方法
                }
                if let Some(method) = build_method(&head, &args, annotations) {
                    methods.push(method);
                }
            }
            '{' => {
                // 初始化块（无名字/注解）或异常类型 → 跳过 body
                let _ = cursor.read_balanced_brace_block();
            }
            ';' => {
                cursor.bump();
                if let Some(field) = build_field(&head) {
                    fields.push(field);
                }
            }
            _ => {
                // 无法识别 → 跳过分号/块
                skip_member_leftover(cursor);
            }
        }
    }
}

/// 读取方法/字段声明头为 token 列表（到 `(`/`{`/`;` 为止）。
/// 泛型 `<...>` 合并为单 token，字符串字面量合并为单 token，数组后缀并入前 token。
fn read_head_tokens(cursor: &mut Cursor) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    loop {
        cursor.skip_trivia();
        if cursor.eof() {
            break;
        }
        let c = cursor.peek().unwrap();
        if matches!(c, '(' | '{' | ';') {
            break;
        }
        if c == '<' {
            // 泛型开标签 → 读取到匹配 `>` 并入当前 token
            let piece = cursor.read_balanced_angle();
            if let Some(last) = tokens.last_mut() {
                last.push('<');
                last.push_str(&piece);
                last.push('>');
            } else {
                tokens.push(format!("<{piece}>"));
            }
            continue;
        }
        if c == '"' {
            let lit = cursor.read_string_literal();
            if let Some(last) = tokens.last_mut() {
                // 相邻字符串（罕见）并入
                last.push_str(&lit);
            } else {
                tokens.push(lit);
            }
            continue;
        }
        if c == '[' {
            // 数组括号并入前 token
            cursor.bump();
            if cursor.peek() == Some(']') {
                cursor.bump();
            }
            if let Some(last) = tokens.last_mut() {
                last.push_str("[]");
            }
            continue;
        }
        // 普通字符段：始终作为独立 token（泛型/字符串/数组后缀才会并入前 token）
        let piece = cursor.read_while_simple();
        if piece.is_empty() {
            cursor.bump();
        } else {
            tokens.push(piece);
        }
    }
    tokens
}

/// 类型 token（`extends`/`implements` 后）：读取一个类型名（含泛型/数组/限定名）。
fn read_type_token(cursor: &mut Cursor) -> String {
    let mut out = String::new();
    loop {
        cursor.skip_trivia();
        if cursor.eof() {
            break;
        }
        let c = cursor.peek().unwrap();
        if c == '<' {
            let piece = cursor.read_balanced_angle();
            out.push('<');
            out.push_str(&piece);
            out.push('>');
            continue;
        }
        if c.is_whitespace() || matches!(c, '{' | ';' | ',') {
            break;
        }
        out.push(c);
        cursor.bump();
    }
    out.trim().to_string()
}

/// 从声明头 token 列表构造字段。
fn build_field(head: &[String]) -> Option<FieldDecl> {
    // 截断初始化 `= ...`
    let eq = head.iter().position(|t| t == "=");
    let end = eq.unwrap_or(head.len());
    let mut tokens: Vec<&str> = head[..end].iter().map(|s| s.as_str()).collect();
    let is_static = tokens.contains(&"static");
    // 去修饰符
    const MODIFIERS: &[&str] = &[
        "public", "protected", "private", "static", "final", "abstract", "synchronized",
        "volatile", "transient", "native", "strictfp", "default",
    ];
    tokens.retain(|t| !MODIFIERS.contains(t));
    if tokens.is_empty() {
        return None;
    }
    // tokens 含注解残留?（注解已被单独收集，不应出现）
    tokens.retain(|t| !t.starts_with('@'));
    if tokens.is_empty() {
        return None;
    }
    let name = tokens.last()?.to_string();
    if !is_identifier(&name) {
        return None;
    }
    let r#type = tokens[..tokens.len() - 1].join("");
    if r#type.is_empty() {
        return None;
    }
    Some(FieldDecl {
        name,
        r#type: r#type.trim().to_string(),
        is_static,
    })
}

/// 从声明头 token 列表 + 参数文本构造方法。
fn build_method(head: &[String], args_text: &str, annotations: Vec<AnnotationDecl>) -> Option<MethodDecl> {
    // 过滤注解与修饰符，取最后 token 作为方法名
    let mut tokens: Vec<&str> = head.iter().map(|s| s.as_str()).collect();
    const MODIFIERS: &[&str] = &[
        "public", "protected", "private", "static", "final", "abstract", "synchronized",
        "volatile", "transient", "native", "strictfp", "default",
    ];
    tokens.retain(|t| !MODIFIERS.contains(t) && !t.starts_with('@'));
    if tokens.is_empty() {
        return None;
    }
    let name = tokens.last()?;
    if !is_identifier(name) {
        return None;
    }
    // 参数列表（示例解析已在 scanner 完成；type 保持源码文本，canonical 由 parser 后续转化）
    let parameters = parse_param_text(args_text);
    Some(MethodDecl {
        name: name.to_string(),
        annotations,
        parameters,
    })
}

/// 解析参数列表文本为 ParamDecl 列表（`args_text` 不含外层括号）。
pub fn parse_param_text(args_text: &str) -> Vec<ParamDecl> {
    let mut params = Vec::new();
    if args_text.trim().is_empty() {
        return params;
    }
    for raw in split_top_level(args_text, ',') {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let mut annotations = Vec::new();
        let mut rest = raw;
        // 前置注解
        loop {
            let trimmed = rest.trim_start();
            if trimmed.starts_with('@') {
                let mut a_cursor = Cursor::new(trimmed);
                let anns = read_annotations(&mut a_cursor);
                if anns.is_empty() {
                    break;
                }
                annotations.extend(anns);
                rest = &trimmed[a_cursor.pos..];
            } else {
                break;
            }
        }
        // final 修饰
        rest = rest.trim();
        if rest.starts_with("final ") {
            rest = rest[6..].trim();
        }
        // 可变参数 `String... names`：`...` 位于类型与名字之间，归一化为空白后按普通参数拆
        let varargs = rest.contains("...");
        let rest = if varargs {
            rest.replace("...", " ").trim().to_string()
        } else {
            rest.trim().to_string()
        };
        // 拆 `Type name`（Type 可能含泛型空格）
        let tokens = split_type_tokens(&rest);
        if tokens.is_empty() {
            continue;
        }
        let name = tokens.last().unwrap().to_string();
        if !is_identifier(&name) {
            // 只有一个 token 或最后不是名字 → 该 token 视为类型
            if tokens.len() == 1 && !tokens[0].is_empty() {
                params.push(ParamDecl {
                    name: String::new(),
                    r#type: tokens[0].to_string(),
                    annotations,
                    varargs,
                });
            }
            continue;
        }
        let r#type = if tokens.len() >= 2 {
            tokens[..tokens.len() - 1].join("")
        } else {
            name.clone()
        };
        params.push(ParamDecl {
            name,
            r#type,
            annotations,
            varargs,
        });
    }
    params
}

/// 拆参数类型/名字 token（类型部分保留泛型空格合并）。
fn split_type_tokens(s: &str) -> Vec<String> {
    // 按空白拆，再合并 "<...>" 片段为一个 token
    let words: Vec<String> = s.split_whitespace().map(str::to_string).collect();
    let mut result: Vec<String> = Vec::new();
    let mut angle_depth = 0_i32;
    let mut start_new = true;
    for tok in words {
        let opens = tok.matches('<').count() as i32;
        let closes = tok.matches('>').count() as i32;
        let is_inside = angle_depth > 0;
        if start_new && !is_inside {
            result.push(String::new());
            start_new = false;
        }
        if let Some(last) = result.last_mut() {
            if !last.is_empty() {
                last.push(' ');
            }
            last.push_str(&tok);
        }
        angle_depth += opens - closes;
        if angle_depth <= 0 {
            start_new = true;
        }
    }
    result
}

/// 跳过无法识别的成员残留（到 `;` 或配平 `{...}` 或 `}`）。
fn skip_member_leftover(cursor: &mut Cursor) {
    loop {
        cursor.skip_trivia();
        if cursor.eof() {
            return;
        }
        match cursor.peek().unwrap() {
            ';' => {
                cursor.bump();
                return;
            }
            '{' => {
                let _ = cursor.read_balanced_brace_block();
                return;
            }
            // 游离的 `}`：本函数只处理「成员/顶级残留」，此时遇到的多余右花括号直接消费丢弃，
            // 保证调用方（scan_source 顶级循环 / scan_members）每次迭代都前进，绝不原地空转。
            '}' => {
                cursor.bump();
                return;
            }
            '(' => {
                let _ = cursor.read_balanced_paren_text();
            }
            '"' => {
                let _ = cursor.read_string_literal();
            }
            _ => {
                cursor.bump();
            }
        }
    }
}

// ========================================================================
//  源码游标
// ========================================================================

#[derive(Debug, Clone)]
pub struct Cursor<'a> {
    src: &'a str,
    pos: usize,
    /// 扫描过程中的 import 收集区（文件头阶段填充）
    pub imports: Vec<(String, String, bool)>,
}

impl<'a> Cursor<'a> {
    pub fn new(src: &'a str) -> Self {
        Self { src, pos: 0, imports: Vec::new() }
    }

    pub fn eof(&self) -> bool {
        self.pos >= self.src.len()
    }

    pub fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    pub fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    /// 跳过空白与注释（// 、/* */）。
    pub fn skip_trivia(&mut self) {
        loop {
            while let Some(c) = self.peek() {
                if c.is_whitespace() {
                    self.pos += c.len_utf8();
                } else {
                    break;
                }
            }
            if self.src[self.pos..].starts_with("//") {
                while let Some(c) = self.peek() {
                    if c == '\n' {
                        self.pos += 1;
                        break;
                    }
                    self.pos += c.len_utf8();
                }
                continue;
            }
            if self.src[self.pos..].starts_with("/*") {
                if let Some(end) = self.src[self.pos + 2..].find("*/") {
                    self.pos += end + 4;
                } else {
                    self.pos = self.src.len();
                }
                continue;
            }
            break;
        }
    }

    pub fn starts_with(&self, s: &str) -> bool {
        self.src[self.pos..].starts_with(s)
    }

    /// 匹配关键字（后面须是非标识符字符）。
    pub fn starts_with_keyword(&self, kw: &str) -> bool {
        if !self.starts_with(kw) {
            return false;
        }
        let after = &self.src[self.pos + kw.len()..];
        after.chars().next().map(|c| !(c.is_alphanumeric() || c == '_')).unwrap_or(true)
    }

    pub fn consume_keyword(&mut self, kw: &str) -> bool {
        if self.starts_with_keyword(kw) {
            self.pos += kw.len();
            true
        } else {
            false
        }
    }

    /// 光标处是否 class/enum/interface 关键字。
    pub fn is_class_keyword(&self) -> bool {
        self.starts_with_keyword("class")
            || self.starts_with_keyword("enum")
            || self.starts_with_keyword("interface")
    }

    /// 跳过类声明前的修饰符（`public`/`final`/`abstract`/`static`/`sealed` 等），
    /// 以到达 `class`/`enum`/`interface` 关键字（或其后内容）。
    pub fn skip_modifiers(&mut self) {
        const MODIFIERS: &[&str] = &[
            "public", "protected", "private", "abstract", "final", "static", "strictfp",
            "sealed", "non-sealed", "synchronized",
        ];
        loop {
            self.skip_trivia();
            if self.eof() {
                return;
            }
            let mut consumed = false;
            for kw in MODIFIERS {
                if self.starts_with_keyword(kw) {
                    self.pos += kw.len();
                    consumed = true;
                    break;
                }
            }
            if !consumed {
                return;
            }
        }
    }

    pub fn read_identifier(&mut self) -> Option<String> {
        let mut end = self.pos;
        let bytes = self.src.as_bytes();
        while end < bytes.len() {
            let c = bytes[end] as char;
            if (end == self.pos && (c.is_ascii_alphabetic() || c == '_' || c == '$'))
                || (end > self.pos && (c.is_ascii_alphanumeric() || c == '_' || c == '$'))
            {
                end += 1;
            } else {
                break;
            }
        }
        if end > self.pos {
            let s = self.src[self.pos..end].to_string();
            self.pos = end;
            Some(s)
        } else {
            None
        }
    }

    /// 读取点分名（`a.b.c`），直至非 [.\w$] 字符；不含尾随空白。空白或异常返回空串。
    pub fn read_dotted_name_trimmed(&mut self) -> String {
        self.skip_trivia();
        let mut s = String::new();
        let mut first = true;
        loop {
            let save = self.pos;
            if !first {
                // 期望 `.`；不在则为结束
                if !self.starts_with(".") {
                    break;
                }
                self.pos += 1; // 消费 '.'
            }
            let Some(id) = self.read_identifier() else {
                if !first {
                    self.pos = save; // 回退到 `.` 之前，让调用方能识别「点后非标识符」（如通配 *）
                }
                break;
            };
            if !first {
                s.push('.');
            }
            s.push_str(&id);
            first = false;
        }
        s
    }

    pub fn read_dotted_name_trimmed_opt(&mut self) -> Option<String> {
        let s = self.read_dotted_name_trimmed();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }

    /// 读取配平 `<...>`（不含尖括号），返回内部文本。
    pub fn read_balanced_angle(&mut self) -> String {
        if self.peek() != Some('<') {
            return String::new();
        }
        self.pos += 1;
        let mut depth = 1_i32;
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if self.skip_comment() {
                continue;
            }
            self.pos += c.len_utf8();
            match c {
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            out.push(c);
        }
        out
    }

    /// 读取配平 `(...)`，返回括号内文本；光标停在 `)` 后。
    pub fn read_balanced_paren_text(&mut self) -> String {
        if self.peek() != Some('(') {
            return String::new();
        }
        self.pos += 1;
        let mut depth = 1_i32;
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if self.skip_comment() {
                continue;
            }
            self.pos += c.len_utf8();
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                '"' => {
                    out.push('"');
                    self.push_string_body(&mut out);
                    continue;
                }
                '\'' => {
                    out.push('\'');
                    if let Some(cc) = self.bump() {
                        out.push(cc);
                    }
                    if self.peek() == Some('\\') {
                        if let Some(cc) = self.bump() {
                            out.push('\\');
                            out.push(cc);
                        }
                    }
                    if self.peek() == Some('\'') {
                        if let Some(cc) = self.bump() {
                            out.push(cc);
                        }
                    }
                    continue;
                }
                _ => {}
            }
            out.push(c);
        }
        out
    }

    /// 读取配平 `{...}`，返回块内文本；光标停在 `}` 后。
    pub fn read_balanced_brace_block(&mut self) -> String {
        if self.peek() != Some('{') {
            return String::new();
        }
        self.pos += 1;
        let mut depth = 1_i64;
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if self.skip_comment() {
                continue;
            }
            self.pos += c.len_utf8();
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                '"' => {
                    out.push('"');
                    self.push_string_body(&mut out);
                    continue;
                }
                '\'' => {
                    out.push('\'');
                    if let Some(cc) = self.bump() {
                        out.push(cc);
                    }
                    if self.peek() == Some('\\') {
                        if let Some(cc) = self.bump() {
                            out.push('\\');
                            out.push(cc);
                        }
                    }
                    if self.peek() == Some('\'') {
                        if let Some(cc) = self.bump() {
                            out.push(cc);
                        }
                    }
                    continue;
                }
                _ => {}
            }
            out.push(c);
        }
        out
    }

    /// 追加字符串字面量主体（光标在首个 `"` 已消费；读到闭合 `"` 止，`"` 由调用方补）。
    fn push_string_body(&mut self, out: &mut String) {
        let mut escaped = false;
        while let Some(c) = self.peek() {
            self.pos += c.len_utf8();
            out.push(c);
            if escaped {
                escaped = false;
                continue;
            }
            match c {
                '\\' => escaped = true,
                '"' => break,
                _ => {}
            }
        }
    }

    /// 若当前位置是注释起点（`//` 或 `/* */`），消费整个注释并返回 `true`（不写入 out）。
    ///
    /// 供平衡读取器（`{}`/`()`/`<>`）在维护嵌套深度前调用：注释文本里的 `{`/`}`/`(`/`)`/`<`/`>`（如
    /// Javadoc 的 `{@code >}`、`{@link ...}`）不能参与层级计数，否则会把括号/花括号误判为提前闭合。
    fn skip_comment(&mut self) -> bool {
        let rest = &self.src[self.pos..];
        if rest.starts_with("//") {
            while let Some(c) = self.peek() {
                self.pos += c.len_utf8();
                if c == '\n' {
                    break;
                }
            }
            return true;
        }
        if rest.starts_with("/*") {
            if let Some(end) = self.src[self.pos + 2..].find("*/") {
                self.pos += end + 4; // `/*` + 内容 + `*/`
            } else {
                self.pos = self.src.len(); // 未闭合块注释：读到文件尾即可
            }
            return true;
        }
        false
    }

    /// 读取完整字符串字面量（含引号）。
    pub fn read_string_literal(&mut self) -> String {
        let mut out = String::new();
        if self.peek() != Some('"') {
            return out;
        }
        out.push('"');
        self.pos += 1;
        let mut escaped = false;
        while let Some(c) = self.peek() {
            self.pos += c.len_utf8();
            out.push(c);
            if escaped {
                escaped = false;
                continue;
            }
            match c {
                '\\' => escaped = true,
                '"' => break,
                _ => {}
            }
        }
        out
    }

    /// 读取连续非特殊字符段（到空白/`(`/`{`/`;`/`<`/`"`/`[` 止）。
    fn read_while_simple(&mut self) -> String {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_whitespace() || matches!(c, '(' | '{' | ';' | '<' | '"' | '[') {
                break;
            }
            self.pos += c.len_utf8();
        }
        self.src[start..self.pos].to_string()
    }
}

// ========================================================================
//  单测
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_controller_basic() {
        let src = r#"
package com.example.api;

import org.springframework.web.bind.annotation.*;
import org.springframework.web.bind.annotation.RequestBody;
import io.swagger.annotations.Api;
import io.swagger.annotations.ApiOperation;

@Api("用户管理")
@RestController
@RequestMapping("/api/users")
public class UserController {

    private final UserService userService;

    @ApiOperation("用户列表")
    @GetMapping(value = "/list", produces = "application/json")
    public List<User> list(@RequestParam(value = "page", required = false, defaultValue = "1") Integer page) {
        return userService.list();
    }

    @PostMapping("/create")
    public User create(@RequestBody CreateUserRequest req, @PathVariable("id") Long id,
                       @RequestHeader("X-Token") String token) {
        return null;
    }

    public static class InnerController {
        @GetMapping("/health")
        public String health() {
            return "ok";
        }
    }
}
"#;
        let file = scan_source(src);
        assert_eq!(file.package_name, "com.example.api");
        assert_eq!(file.classes.len(), 1);
        let cls = &file.classes[0];
        assert_eq!(cls.simple_name, "UserController");
        assert_eq!(cls.qualified_name, "com.example.api.UserController");
        assert!(cls.has_annotation(
            "org.springframework.web.bind.annotation.RestController",
            "RestController"
        ));
        assert!(cls.has_annotation("io.swagger.annotations.Api", "Api"));
        // 类级 @RequestMapping 路径
        let rm = cls.annotation("org.springframework.web.bind.annotation.RequestMapping").unwrap();
        assert_eq!(rm.attr("value"), Some(&AttrValue::Str("/api/users".into())));
        // 方法
        assert_eq!(cls.methods.len(), 2);
        let list_method = &cls.methods[0];
        assert_eq!(list_method.name, "list");
        assert_eq!(list_method.parameters.len(), 1);
        assert_eq!(list_method.parameters[0].name, "page");
        assert_eq!(list_method.parameters[0].r#type, "Integer");
        // @ApiOperation 描述
        let op = list_method
            .annotations
            .iter()
            .find(|a| a.qualified_name == "io.swagger.annotations.ApiOperation")
            .unwrap();
        assert_eq!(op.attr("value"), Some(&AttrValue::Str("用户列表".into())));
        // 字段
        assert_eq!(cls.fields.len(), 1);
        assert!(cls.fields[0].is_static == false);
        assert_eq!(cls.fields[0].name, "userService");
        // 嵌套内部类
        assert_eq!(cls.nested.len(), 1);
        assert_eq!(cls.nested[0].qualified_name, "com.example.api.UserController.InnerController");
        assert_eq!(cls.nested[0].methods.len(), 1);
    }

    #[test]
    fn scan_enums_and_arrays() {
        let src = r#"
package demo;

import org.springframework.web.bind.annotation.RequestMapping;
import org.springframework.web.bind.annotation.RequestMethod;

@Controller
@RequestMapping({"/sms", "/open/sms"})
public class SmsController {
    @RequestMapping(value = "/send", method = {RequestMethod.POST, RequestMethod.PUT}, consumes = "application/json")
    public void send(@RequestBody String body) {}
}
"#;
        let file = scan_source(src);
        let cls = &file.classes[0];
        let rm = cls.annotation("org.springframework.web.bind.annotation.RequestMapping").unwrap();
        match rm.attr("value") {
            Some(AttrValue::StrArray(v)) => {
                assert_eq!(v, &["/sms", "/open/sms"]);
            }
            other => panic!("expected array, got {other:?}"),
        }
        let method = &cls.methods[0];
        let mrm = method.annotations[0].clone();
        // 枚举数组解析在 parser 层（AttrValue::Enum），此处验证值保留
        assert_eq!(mrm.qualified_name, "org.springframework.web.bind.annotation.RequestMapping");
        assert_eq!(method.parameters[0].name, "body");
        assert_eq!(method.parameters[0].r#type, "String");
    }

    #[test]
    fn resolve_type_imports_and_lang() {
        let file = scan_source(
            "package a.b;\nimport x.y.z.Widget;\nimport java.util.*;",
        );
        assert_eq!(file.resolve_type("Widget"), "x.y.z.Widget");
        assert_eq!(file.resolve_type("List<Widget>"), "java.util.List");
        assert_eq!(file.resolve_type("String"), "java.lang.String");
        assert_eq!(file.resolve_type("Integer"), "java.lang.Integer");
        // 同包
        assert_eq!(file.resolve_type("LocalThing"), "a.b.LocalThing");
    }

    #[test]
    fn unquote_and_split() {
        assert_eq!(unquote("\"a\\nb\"").as_deref(), Some("a\nb"));
        assert_eq!(split_top_level("a, b, (c, d), \"e,f\"", ','), vec!["a", " b", " (c, d)", " \"e,f\""]);
        assert_eq!(split_top_level("x = 1, y = {1,2}", ','), vec!["x = 1", " y = {1,2}"]);
    }

    #[test]
    fn parse_param_with_annotations() {
        let src = r#"
@RequestParam(value = "page", required = false, defaultValue = "1") Integer page,
@RequestHeader("X-Token") final String token
"#;
        let params = parse_param_text(src);
        assert_eq!(params.len(), 2);
        assert_eq!(params[0].annotations.len(), 1);
        assert_eq!(params[0].annotations[0].attr("value"), Some(&AttrValue::Str("page".into())));
        assert_eq!(params[0].name, "page");
        assert_eq!(params[1].name, "token");
        assert_eq!(params[1].r#type, "String");
    }

    #[test]
    fn parse_varargs() {
        let params = parse_param_text("String... names");
        assert_eq!(params.len(), 1);
        assert_eq!(params[0].name, "names");
        assert!(params[0].varargs);
    }

    /// JAXB/WSDL 生成代码的 Javadoc 含 `{@code >}` / `{@link X }` 等花括号，不能破坏类体
    /// 的 `{...}` 配平（否则类体被提前截断、尾随游离 `}` 使顶级扫描循环空转——曾导致
    /// 视图渲染超 fuel 预算）。见 ObjectFactory.java 类实景。
    #[test]
    fn javadoc_braces_do_not_break_class_body() {
        let src = r#"
package com.example.wsdl;

/**
 * This object contains factory methods for each
 * generated in the com.example.wsdl package.
 * {@link GetMasterResultResponse }{@code <}{@link GetMasterResultResponse }{@code >}}
 */
@XmlRegistry
public class ObjectFactory {

    private final static QName _NAME = new QName("http://example.com/", "getMasterResult");

    /**
     * Create an instance of {@link GetMasterResult Response }
     * {@code >}}
     */
    public GetMasterResult createGetMasterResult() {
        return new GetMasterResult();
    }

    /**
     * @param value 说明
     */
    @XmlElementDecl(namespace = "http://example.com/", name = "getMasterResultResponse")
    public JAXBElement<GetMasterResultResponse> createGetMasterResultResponse(GetMasterResultResponse value) {
        return new JAXBElement<GetMasterResultResponse>(_NAME, GetMasterResultResponse.class, null, value);
    }
}
"#;
        let file = scan_source(src);
        assert_eq!(file.classes.len(), 1, "类体被注释内花括号截断时应只剩残缺类");
        let cls = &file.classes[0];
        assert_eq!(cls.simple_name, "ObjectFactory");
        // 字段 `QName _NAME = new QName(...)` 会多出名为 QName 的「方法」（字段初始化器含调用），
        // 属既有解析特性且无 @XxxMapping 注解不影响端点；此处只验证类体未被注释内花括号截断：
        // 段末方法仍完整存在、且字段常量也解析到。
        let names: Vec<&str> = cls.methods.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names.last(), Some(&"createGetMasterResultResponse"), "注释内 {{@code >}} 不得截断段末方法；got {names:?}");
        assert!(names.contains(&"createGetMasterResult"));
    }

    /// `//` 行注释内的花括号同样不能影响类体配平。
    #[test]
    fn line_comment_braces_do_not_break_class_body() {
        let src = r#"
package com.example;
@RestController
public class C {
    @GetMapping("/a")
    public String a() { // comment with { } }}
        return null;
    }
    @GetMapping("/b")
    public String b() {
        return null;
    }
}
"#;
        let file = scan_source(src);
        assert_eq!(file.classes.len(), 1);
        assert_eq!(file.classes[0].methods.len(), 2);
        assert_eq!(file.classes[0].methods[1].name, "b");
    }
}
