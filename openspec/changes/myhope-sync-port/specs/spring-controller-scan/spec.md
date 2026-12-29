# Spec Delta

## Purpose

扫描 Java/Spring Boot 项目的 Controller 注解与端点，解析路径/方法/参数/描述及复杂的请求体结构，产出与旧 IntelliJ 插件行为一致的端点模型，供同步与 UI 消费。

## ADDED Requirements

### Requirement: 识别 Spring Controller 类
插件 SHALL 在项目源码范围内扫描标注 `@RestController` 或 `@Controller` 的 Java 类（含内部类），并读取类级 `@RequestMapping` 路径前缀与 `@Api` 标签。

#### Scenario: 扫描含 Controller 的项目
- **WHEN** 用户触发接口扫描且项目中存在 `@RestController` 标注类
- **THEN** 插件产出按 Controller 分组的端点列表，集合标题按 `@Api` 值 → 类级路径 → 类名 的优先级决定

#### Scenario: 同时支持 `@Controller`
- **WHEN** 类仅标注 `@Controller`（非 Rest）
- **THEN** 该类同样被识别并解析其端点

#### Scenario: 内部类 Controller
- **WHEN** Controller 类是另一个类的内部类
- **THEN** 内部类仍被独立识别并生成独立分组

### Requirement: 解析方法级映射注解
插件 SHALL 识别 `@RequestMapping`、`@GetMapping`、`@PostMapping`、`@PutMapping`、`@DeleteMapping`、`@PatchMapping`，解析 value/path（单值与数组写法）与方法列表，按「类级路径 × 方法路径 × HTTP 方法」笛卡尔积生成端点，拼接完整路径。

#### Scenario: 数组路径
- **WHEN** 方法使用 `@GetMapping({"/a", "/b"})` 且类级路径为 `/api`
- **THEN** 生成 `/api/a` 与 `/api/b` 两个端点

#### Scenario: 类级路径为空
- **WHEN** 类无 `@RequestMapping` 路径且方法与路径为 `/users`
- **THEN** 生成完整路径 `/users`

### Requirement: 解析端点参数
插件 SHALL 解析 `@PathVariable`、`@RequestParam`、`@RequestBody`、`@RequestHeader` 注解参数，提取名称/类型/来源/是否必填/默认值；未标注的参数按 `@RequestParam` 处理。`consumes` 属性按单值或数组读取。

#### Scenario: 完整的参数标注
- **WHEN** 方法含 `@PathVariable Long id`、`@RequestParam(required=false) String name`、`@RequestBody CreateVO body`、`@RequestHeader("X-Token") String token`
- **THEN** 分别生成 PATH/QUERY/BODY/HEADER 四类参数且各字段正确

#### Scenario: 无注解参数默认 QUERY
- **WHEN** 参数无任何 Spring 参数注解
- **THEN** 该参数按 QUERY 来源、必填处理

### Requirement: 复杂类型字段展开
插件 SHALL 对复杂对象类型递归展开非静态字段名（含继承字段，子类同名优先，点号表示法，限深 3），并对 `@RequestBody` 类型递归生成 JSON 骨架（展示用）与 JSON 模板（同步用，真实占位值），识别枚举、集合（List/Set/Collection 等）、Map、数组与 JDK 值类型，深度上限 4。跨文件按 import/包名定位被引用类型。

#### Scenario: 嵌套对象展开为 query 参数
- **WHEN** `UserQuery{name, age, address{street, city}}` 作为无 `@RequestBody` 参数
- **THEN** 展开为 `name`、`age`、`address.street`、`address.city`

#### Scenario: 生成 JSON 骨架
- **WHEN** `@RequestBody CreateUserRequest` 含 String/int/嵌套 Address/List\<String\> 字段
- **THEN** 骨架为 `{"name":"...","age":...,"address":{"street":"...","city":"..."},"tags":["..."]}`

#### Scenario: 生成 JSON 模板
- **WHEN** 同一类型的 `@RequestBody` 参数
- **THEN** 模板占位值为 `{"name":"","age":0,"address":{"street":"","city":""},"tags":[]}`

### Requirement: 提取端点描述
插件 SHALL 从 `@ApiOperation(value)` 与 Swagger v3 `@Operation(summary)` 提取方法描述，作为端点描述。

#### Scenario: 方法有 ApiOperation
- **WHEN** 方法标注 `@ApiOperation("查询用户")`
- **THEN** 端点描述为 `查询用户`

### Requirement: 常量引用解析
插件 SHALL 解析注解属性中的编译期常量引用（如 `MediaType.APPLICATION_JSON_VALUE`），取其初始化值作为字符串。

#### Scenario: consumes 使用常量
- **WHEN** `@PostMapping(consumes = MediaType.APPLICATION_JSON_VALUE)`
- **THEN** consumes 解析为 `application/json`
