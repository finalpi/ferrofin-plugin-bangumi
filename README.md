# Bangumi for Ferrofin

为电影、番剧、季度和分集提供 Bangumi 元数据，可选择向 Bangumi 报告已看状态。插件使用 Ferrofin WASM 接口 `ferrofin:plugin@0.5.0`，兼容 Ferrofin 1.6 系列。

## 安装与更新

在控制台的插件仓库中添加以下地址，再从目录安装 **Bangumi** 并重启 Ferrofin。

```text
https://raw.githubusercontent.com/finalpi/ferrofin-plugin-bangumi/gh-pages/manifest.json
```

也可从 [Releases](https://github.com/finalpi/ferrofin-plugin-bangumi/releases/latest) 下载 `ferrofin_plugin_bangumi.wasm`，放到 Ferrofin 数据目录的 `plugins/` 下，重启后启用。使用仓库安装可通过 Ferrofin 的插件更新任务获取新版本。升级时只保留一份相同 GUID 的组件。

在“控制台 → 媒体库”编辑目标库，按媒体类型勾选 **Bangumi**，分别调整元数据与图片的顺序。已有本地 NFO 和锁定字段优先。建议先刷新一个条目检查结果。插件设置页的“查询预览”只查询来源。

## 刮削规则

- 优先采用已有的 `Bangumi` ID。剧、季和电影使用条目 ID，分集使用章节 ID。支持文件名标记 `[bgm-253]` 与分集标记 `[bgmep-519]`。
- 缺少 ID 时按中日文标题、类型、年份匹配。遇到同名歧义会跳过。可关闭自动搜索，只处理明确的 ID。
- 例如 `星际牛仔 (1998)/Season 1/Cowboy Bebop - S01E01.mkv`。没有章节 ID 时按普通章节顺序取集数。第二季及以后的季目录可用 `Season 2 [bgm-条目编号]` 明确指定该季条目。特别篇、合并集建议直接给章节 ID。
- 返回简介、年份、评分、标签、动画制作公司和封面，具体取决于条目提供的字段。剧集章节简介按来源原文返回。查询仅使用 `api.bgm.tv`，图片来自 `lain.bgm.tv`。

## 观看同步

同步默认关闭。一个实例绑定一位 Ferrofin 用户和一个 Bangumi 账号。先在 [Bangumi](https://next.bgm.tv/demo/access-token) 生成具有收藏写权限的个人访问令牌，在插件设置页选择用户、填写令牌，确认后开启同步。令牌仅发送到 Bangumi API，存放在管理员插件配置中，应保护该目录及备份。

1. 点击“导入已有 ID”读取现有电影和分集的 Bangumi 关联，或刷新目标条目的元数据。导入只在本地建立映射。
2. 已绑定用户停止播放且进度达到阈值（默认 90%）后，按已知 ID 单向标记“看过”。番剧需先在 Bangumi 收藏。成功操作本地去重；失败可用补报任务重试。
3. 可另行开启“补报”并在计划任务中执行 **Bangumi 补报已看**，检查最近 50 个已看条目，每次最多写入 5 条，含手动标记的条目。此选项可能同步启用前的记录。

不会上报秒级进度、评分或评论，也不会自动取消已看。更换绑定账号时请同时更换令牌。详见 [Bangumi API](https://github.com/bangumi/api)。

## 中文标题

0.2.0 起，启用“提供中文标题”后，支持扩展接口的 [Ferrofin 服务器](https://github.com/finalpi/ferrofin) 可在一次刮削中读取标题和简介。关闭该选项仅停止提交标题。旧版服务端可继续使用基础元数据接口。标题使用媒体库原有的优先级、字段锁和刷新规则。仅刷新目标条目即可验证。

## 构建

安装 Rustup，使用仓库中固定的 Rust 工具链和 wasm32-wasip2 目标。

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
bash build.sh
```

产物位于 `dist/`。主分支的新版本通过 GitHub Actions 测试、发布 WASM 和更新含 SHA-256 的安装清单。发布前修改 `Cargo.toml` 和 `Cargo.lock` 中的插件版本。

基于 [Ferrofin 官方插件模板](https://github.com/mangoleaf/ferrofin-plugin-template) 独立实现，使用 MIT 许可。配置页和查询接口限管理员操作。
