# Spec Delta

## Purpose

编辑器内根据光标所在的 Spring 映射方法，提供 Copy Full URL / Copy Path Only / Copy as cURL / Copy to JSON 四个右键动作，并从对应模块读取 `server.port`，行为与旧 IntelliJ 插件一致。

## ADDED Requirements

### Requirement: Copy Full URL
插件 SHALL 在编辑器右键菜单提供「Copy Full URL」，当光标位于带 Spring 映射注解的方法上时可用；复制内容为完整 URL（含 host `127.0.0.1:<port>` 与完整路径，保留 `{pathVar}` 占位，可选查询串含 required 参数）。

#### Scenario: 复制完整 URL
- **WHEN** 光标位于 `@GetMapping("/users/{id}")` 方法且模块 server.port=8080
- **THEN** 剪贴板写入 `http://127.0.0.1:8080/users/{id}`（含 required 查询参数时追加 `?key=value` 或 `?key={key}` 占位）

#### Scenario: 非 Controller 方法不可用
- **WHEN** 光标位于无映射注解的方法上
- **THEN** 菜单项置灰/不可见

### Requirement: Copy Path Only
插件 SHALL 提供复制纯路径（不含 host 与端口）的动作，其余可用性判定与 Copy Full URL 一致。

#### Scenario: 复制纯路径
- **WHEN** 光标位于 `@PostMapping("/orders")` 方法
- **THEN** 剪贴板写入 `/orders`

### Requirement: Copy as cURL
插件 SHALL 提供生成可执行 cURL 命令的动作：`curl -X <METHOD> '<urlWithQuery>'`，有 `@RequestBody` 时追加 `-H 'Content-Type: application/json' -d '<JSON 模板>'`，有 `@RequestHeader` 时逐项追加 `-H 'name: value'`（value 为空串也加）。

#### Scenario: 含 body 与 header 的 cURL
- **WHEN** 方法含 `@RequestBody CreateVO` 与 `@RequestHeader("X-Token")`
- **THEN** 生成的 cURL 同时包含两个 header 与 `-d` JSON 模板

### Requirement: Copy to JSON
插件 SHALL 在光标位于 Spring 映射方法请求参数（类型非标量）或类声明头部时提供「Copy to JSON」，把该类型递归展开为 JSON 模板（真实占位值）复制到剪贴板。

#### Scenario: 参数类型转 JSON
- **WHEN** 光标位于映射方法参数 `CreateUserRequest vo` 的类型名或参数名上
- **THEN** 剪贴板写入该类型递归展开的 JSON 模板（String→""、int→0、嵌套对象递归）

#### Scenario: 标量类型不可用
- **WHEN** 光标位于 `String`/`int` 等标量参数类型上
- **THEN** Copy to JSON 不激活

### Requirement: server.port 解析
插件 SHALL 从光标所在模块的 resources 下按 `application.yml` / `application.yaml` / `application.properties` 优先级解析 `server.port`；YAML 仅当顶层为 `server:` 块时取其缩进子级首个 `port:`；解析失败或无配置时默认 8080。

#### Scenario: 从 properties 读取端口
- **WHEN** 模块 resources 下 `application.properties` 含 `server.port=9000`
- **THEN** Copy Full URL 使用端口 9000

#### Scenario: 无配置用默认端口
- **WHEN** 模块无任何 application 配置文件
- **THEN** Copy Full URL 使用默认 8080
