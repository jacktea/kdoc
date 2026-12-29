# KDoc

面向结构化技术文档的领域模型、跨语言契约、编辑器与呈现边界，以及多格式转换与离线往返协作体系。它以编辑器无关的持久化文档为中心，划清文档内容本身与宿主系统元数据、外部资源及转换格式之间的边界。

## Language

### 文档核心结构

**KDoc Document**:
编辑器无关的唯一持久化结构化文档，由严格封闭的文档根与有序的顶层 **Section** 和 **Block** 组成，不包含标题、所属 **Space**、语言区域或审批状态等 **Host** 外围元数据。
_Avoid_: Tiptap JSON、编辑器状态（Editor State）、富文本正文、原始 HTML

**Section**:
仅允许出现在 **KDoc Document** 顶层的语义分段容器，用于将一组有序 **Block** 归为独立的逻辑单元，不可嵌套在其他 **Section** 或 **Structural Container** 内。
_Avoid_: 章节（Chapter）、分组块（Group Block）、子文档（Sub-document）

**Block**:
构成 **KDoc Document** 正文流的独立结构单元，每个 **Block** 均须持有文档内唯一且稳定的 **Block ID**，涵盖文本块、媒体块、引用块、列表与容器块。
_Avoid_: 节点（Node，泛指含根节点与行内节点）、元素（Element）、段落（Paragraph）

**Block ID**:
赋予每个 **Block** 与 **Section** 的不透明、文档内唯一且跨保存稳定的标识符，用于锚定跨文档引用、**Block Patch**、**Block Permission**、**Document Diff** 与 **Annotation Anchor**。
_Avoid_: 数据库主键（Primary Key）、UUID、行号（Line Number）、DOM ID

**Structural Container**:
计入写时嵌套深度上限的复合布局与分组类 **Block**（包括折叠详情、标签页组、提示框、步骤组、表格、引用块与多栏布局）；普通列表与顶层 **Section** 不属于 **Structural Container**。
_Avoid_: 任意容器块（Container Block）、布局块（Layout Block）、列表容器

**Container Item**:
只能依附于特定父容器存在的受保护子结构 **Block**（如表格行与单元格、标签页项、步骤项、分栏列、列表项与任务项），不可脱离父容器独立存在或在 **Block Patch** 中被单独删除、移动。
_Avoid_: 独立块（Standalone Block）、自由块（Free Block）、子块（Child Block）

**Inline**:
位于文本类 **Block** 内部的行内内容单元（包括文本、硬换行、用户提及与行内公式），不携带 **Block ID**。
_Avoid_: 行内块（Inline Block）、文本节点（Text Node）

**Mark**:
附着在文本 **Inline** 上的语义或格式标注（如粗体、斜体、超链接、高亮、文本样式与 **Document Link**），不以顺序定义样式优先级，且代码块内的文本不允许携带任何 **Mark**。
_Avoid_: 样式属性（Style Attribute）、HTML 标签（Tag）、装饰器（Decoration）

### 宿主、引用与外部资源

**Host**:
集成或调用 kdoc 能力的上层业务系统，负责管理 **Space**、**Working Copy**、**Approved Revision**、访问鉴权、实体存在性校验以及所有外部引用与资源的解析。
_Avoid_: 渲染器（Renderer）、编辑器内核（Editor Core）、校验器（Validator）

**Working Copy**:
文档在 **Host** 侧当前可编辑的草稿状态，尚未固化为只读的 **Approved Revision**。
_Avoid_: 历史修订（Revision）、已发布版（Published Version）、编辑器内存态

**Approved Revision**:
经审批固化、不可变的文档或 **Snippet** 历史版本；**Snippet Reference**、**Frozen Excerpt** 以及已批准口径的导出均以精确的 **Approved Revision** 为依据。
_Avoid_: 草稿（Working Copy）、浮动最新版本（Latest）、发布站点（Publication）

**Document Link**:
附着在连续文本范围上的行内跨文档链接 **Mark**，以唯一的出现标识区分同一次引用，指向目标文档或其特定 **Block**，且不可与其他链接重叠。
_Avoid_: 外部超链接（External Link）、文档引用（Document Reference）、双向链接（Backlink）

**Document Reference**:
指向目标文档特定 **Block** 的独立引用型 **Block**，用于在当前文档中以只读关联卡片或 **Frozen Excerpt** 形式呈现被引用块。
_Avoid_: 文档链接（Document Link）、文档嵌入（Document Include）、引用块（Blockquote）

**Document Include**:
将目标文档整篇或指定 **Block** 展开融入当前正文流的嵌入型 **Block**，可省略版本以追踪实时内容，也可固定 **Approved Revision** 并配置标题层级偏移。
_Avoid_: 文档引用（Document Reference）、片段引用（Snippet Reference）、内容拷贝（Copy）

**Snippet**:
由 **Host** 独立维护、可跨文档复用的多语言内容片段，按精确的 **Approved Revision** 进行版本化管理。
_Avoid_: 文档模板（Template）、宏（Macro）、公共文档（Shared Document）

**Snippet Reference**:
在 **KDoc Document** 中按精确正整数 **Approved Revision** 引用某个 **Snippet** 的只读 **Block**，禁止引用未批准或浮动版本。
_Avoid_: 动态片段（Live Snippet）、文档嵌入（Document Include）、模板占位符

**Frozen Excerpt**:
在发布或只读呈现期为 **Document Reference** 固化生成的目标 **Block** 只读子树快照，不向页面暴露内部 **Block ID** 并抑制内部跳转链接，目标不可用时中性降级而不泄漏元信息。
_Avoid_: 实时预览（Live Preview）、原块副本、悬浮提示（Tooltip）

**Asset**:
由 **Host** 托管的二进制文件资源（如图片与附件），在 **KDoc Document** 中仅以不透明标识引用，不固化访问地址或版本；图片块的替代文本区分省略、显式置空与非空覆写三态。
_Avoid_: 媒体链接（Media URL）、外链图片（External Image）、画板（Drawing）

**Drawing**:
由 **Host** 管理的版本化矢量画板资源，在 **KDoc Document** 中按画板标识与精确版本号以只读块引用，区别于静态图片 **Asset** 及 **Space** 中的独立看板文档。
_Avoid_: 图片素材（Asset）、Mermaid 图表（Mermaid Diagram）、看板文档（Board）

**Embed**:
受白名单约束的第三方媒体嵌入 **Block**，仅保存受控提供方与资源标识，禁止携带任意网址、内嵌框架或脚本。
_Avoid_: iframe、原始嵌入（Raw HTML Embed）、文档嵌入（Document Include）

**API Reference**:
指向 **Host** 托管接口定义及其可选操作项的引用型 **Block**，仅记录结构化标识，接口摘要与跳转路由由 **Host** 在呈现期解析。
_Avoid_: 接口文档正文（OpenAPI Spec）、代码块（Code Block）

### 校验、迁移与编辑契约

**Structural Validation**:
仅检验 **KDoc Document** 是否符合封闭节点集合、属性约束与父子语法形态的校验层，对未知节点与多余属性采取显式拒绝而非静默清洗。
_Avoid_: 格式清洗（Sanitization）、宽松解析（Lenient Parsing）

**Integrity Validation**:
面向已存历史内容的兼容性校验层，在 **Structural Validation** 通过后补充检查全树 **Block ID** 唯一性与 **Document Link** 连续性，但刻意豁免后置新增的写时嵌套限制与引用目标块必填规则。
_Avoid_: 写入校验（Authoring Validation）、存储完整性校验（Checksum）

**Authoring Validation**:
面向新写入与编辑提交的完整校验层，在 **Integrity Validation** 基础上追加 **Structural Container** 嵌套约束与 **Document Reference** 目标 **Block ID** 必填规则；结构未通过时不执行语义补检。
_Avoid_: 兼容性校验（Integrity Validation）、宿主业务校验（Business Validation）

**Migration**:
将解码后的 **KDoc Document** 按规范版本有序分发并无损转换至当前版本的纯值处理边界，显式拒绝不支持的版本，任何失败均不输出部分或降级文档。
_Avoid_: 数据库迁移（DB Migration）、自动修复（Auto-fix）、格式适配器

**Block Patch**:
作用在 **KDoc Document** 副本上的原子块级编辑操作序列（插入、替换、删除与移动），保护 **Container Item** 与非空容器不变量，并要求结果通过 **Authoring Validation**。
_Avoid_: JSON Patch、行级补丁（Line Patch）、就地修改（In-place Mutation）

**Block Permission**:
针对单个 **Block** 定义的六维操作权限集合（编辑、删除、移动、前置插入、后置插入与子块插入），支持沿容器树继承、按块覆写、动态解析与会话新建块策略。
_Avoid_: 文档访问控制（Document ACL）、空间权限（Space Permission）、全局只读模式

**Custom Block**:
由 **Host** 在编辑器运行时注册的业务专用容器或叶子块，用于提供领域定制交互与视图，但在持久化或跨边界导出时必须无损映射为标准 **KDoc Document** 节点，绝不向持久格式泄漏私有类型。
_Avoid_: Schema 扩展节点（Schema Extension）、原生块（Built-in Block）、原始 HTML 块

**Annotation Anchor**:
独立于 **KDoc Document** 之外的纯外置批注定位信息，按划词范围或整块引用绑定到稳定 **Block ID**，永不写入正文且在内容编辑后区分已锚定与失锚状态。
_Avoid_: 内联批注标记（Comment Mark）、修订痕迹（Tracked Changes）

**Document Index**:
单次遍历 **KDoc Document** 提取出的检索与导航索引视图，包含纯文本、归属到顶层 **Block** 的分块文本、标题大纲以及全部 **Document Link**、**Asset** 与 **Drawing** 引用。
_Avoid_: 搜索引擎索引（Search Engine Index）、文档摘要（Summary）

### 呈现、组合与差异合并

**Render Context**:
由 **Host** 传入共享呈现层的同步纯数据解析边界，将 **Asset**、**Drawing**、**Snippet Reference**、**Document Reference**、**Frozen Excerpt**、**Document Include**、**Embed** 与 **API Reference** 解析为受控呈现数据。
_Avoid_: 服务容器（Service Container）、全局上下文（Global State）

**Resource Adapter**:
**Host** 向编辑器、呈现层与差异视图提供的统一资源读取与上传契约，负责按 **Image Source Policy** 解析或接管 **Asset** 与其他外部引用。
_Avoid_: 对象存储客户端（Storage Client）、上传组件（Uploader）

**Image Source Policy**:
约束图片来源合法性的安全边界，区分仅允许托管 **Asset** 与允许受控外链图片两种模式，并始终拦截不安全协议。
_Avoid_: 图片域名白名单（Domain Allowlist）、防盗链策略

**Canonical Markdown**:
供阅读导出与源码差异对比共同遵循的确定性 **KDoc Document** Markdown 表达形态，对不可移植格式采取自然降级而不注入私有围栏或原始 HTML。
_Avoid_: 任意 Markdown（Arbitrary Markdown）、私有方言（Custom Dialect）

**Composed Document**:
将多个来源 **KDoc Document** 按序拼接为单一合法 **KDoc Document** 的可编辑复合视图，可为各来源独立配置只读基线、标题层级偏移与 **Synthetic Header**，并支持按 **Compose Source Map** 拆解写回。
_Avoid_: 合并文档（Merged Document）、导出包（Export Bundle）

**Compose Source Map**:
记录 **Composed Document** 中每个合成 **Block ID** 与其原始来源文档、原始 **Block ID**、只读基线及原始标题层级之间可逆对应关系的映射表。
_Avoid_: JS Source Map、引用清单（Reference List）

**Synthetic Header**:
组装 **Composed Document** 时为某个来源文档自动前置的头部 **Section**，仅用于展示来源分隔与标题，受边界约束保护且拆解时绝不写回源文档。
_Avoid_: 文档标题（Document Title）、源章节（Source Section）

**Document Diff**:
面向两份文档的块级语义对比视图与结果，识别新增、删除、修改与移动的 **Block**，并提供融合、并排与 **Canonical Markdown** 源码三种对比视角。
_Avoid_: 纯文本行对比（Text Line Diff）、三方往返报告（Round-Trip Import Report）

**Merge Decision**:
在 **Document Diff** 合并模式下针对单个差异锚点选择保留左侧或右侧版本的逐块裁决，合并产出必须自动完成标识去重并通过 **Authoring Validation** 产出合法 **KDoc Document**。
_Avoid_: 覆盖保存（Overwrite）、自动合并（Auto-merge）

### 空间、多格式转换与原生包

**Space**:
**Host** 侧承载文档目录树的顶层工作空间，组织有序的文件夹与文档节点，并维护空间级默认语言、默认受众与封面等元数据。
_Avoid_: 项目（Project）、仓库（Repository）、文件夹（Folder）

**Document Kind**:
文档节点在 **Space** 与 **Native Package** 中的内容形态分类，区分结构化 **KDoc Document**、托管文件文档与独立看板文档；面向纯文档格式导出时非结构化文档会被跳过并记录告警。
_Avoid_: 文件扩展名（File Extension）、媒体类型（Media Type）

**Locale Variant**:
同一文档在特定语言区域下的本地化内容变体，独立持有该语言的标题、受众、来源版本状态与 **KDoc Document** 正文。
_Avoid_: 翻译副本（Translation Copy）、历史修订（Approved Revision）

**Content Mode**:
决定导出或打包时选取文档内容口径的全局策略，区分仅采纳 **Approved Revision** 与采纳最新 **Working Copy**。
_Avoid_: 发布状态（Publish Status）、编辑模式（Edit Mode）

**Export Bundle**:
经权限裁剪、空目录移除、文件名规范化与静态引用解析后形成的自包含导出载荷，供 Markdown、Word、PDF 与 EPUB 等人类可读格式转换器统一消费；无权读取的 **Space** 节点静默隐匿且不泄漏计数，其可读子节点向上提升。
_Avoid_: 原生包（Native Package）、压缩归档（ZIP Archive）

**Container Document**:
在 **Space** 目录树中同时拥有自身正文与下级子节点的文档节点，在目录式导出中会建立同名子目录并将自身正文置于其中。
_Avoid_: 文件夹（Folder）、结构容器（Structural Container）

**Native Package**:
面向跨环境无损迁移与存档的原生归档格式（`.dfpkg`），按空间、子树或单文档范围封装目录结构、各 **Document Kind** 条目、多语言 **Locale Variant** 及全部关联 **Asset**、**Drawing**、**Snippet** 资源，并附带完整性校验信息。
_Avoid_: 导出包（Export Bundle）、普通压缩包（ZIP）、备份镜像（Backup）

**Block ID Inheritance**:
将外部格式导入解析出的 **KDoc Document** 与已有 **Working Copy** 对齐并尽可能复用原有稳定 **Block ID** 的机制，用于避免跨格式回传造成的引用断裂与权限误判。
_Avoid_: 跨包标识重映射（ID Remapping）、随机重新编号

### 离线往返协作与需求交换

**Round-Trip Mode**:
离线往返导出的协作边界模式，区分允许修改正文与结构的协作模式、仅收集批注并拦截正文改动的审阅模式，以及面向需求工程双向交换的 ReqIF 往返模式。
_Avoid_: 单向导出（One-way Export）、只读预览（Read-only Preview）

**Round-Trip Snapshot**:
离线导出 Word 或 ReqIF 时随同固化的三方对比基线契约，记录导出基准文档、各 **Section** 的 **Section Role** 与来源归属、实体锚点映射、来源锁定状态与 **Export Scope Filter**。
_Avoid_: 发布快照（Publication Snapshot）、导出包（Export Bundle）、历史修订（Approved Revision）

**Round-Trip Import Report**:
Word 与 ReqIF 离线回传共用的三方对比预览与审批报告，呈现各条目的变更与冲突分类、归属与 **Block Permission** 违例、新增批注差异及待确认的应用决策。
_Avoid_: 文档差异（Document Diff）、普通导入预览

**Export Scope Filter**:
在 **Round-Trip Snapshot** 中声明的显式导出子集边界（如仅面向外部协作者导出的部分对象与属性），用于在回传三方对比中防止未导出的内部对象或属性被误判为删除或清空。
_Avoid_: 权限裁剪（Permission Trimming）、检索筛选（Search Filter）

**Source Include Mode**:
复合规范离线往返中记录于 **Round-Trip Snapshot** 的来源归属与可变性类别，区分自有来源、实时引用来源与锁定基线来源；对锁定基线来源的离线编辑会在回传时被显式拒绝。
_Avoid_: 文档嵌入（Document Include）、内容模式（Content Mode）

**Section Role**:
在离线往返与 ReqIF 交换中赋予顶层 **Section** 或规范对象的工程语义角色（如标题、需求、接口需求、设计项、信息、测试用例、风险、问题、变更请求、任务与架构组件），用于区分标题与条目抬头及默认覆盖率口径。
_Avoid_: 块类型（Block Type）、文档类型（Document Kind）

**ReqIF Mapping Profile**:
定义规范模型与 OMG ReqIF 1.2 之间对象类型、关系类型、属性、枚举匹配、缺失模式处理及工具扩展保留规则的可配置映射方案。
_Avoid_: Schema 映射、通用导出选项（Export Options）
