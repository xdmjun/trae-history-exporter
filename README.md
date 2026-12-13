# Trae History Exporter

本地导出 Trae AI IDE 会话历史为 Markdown 文件。

## 功能特性

- **自动扫描**：自动检测本地 Trae 数据库路径
- **内存提取密钥**：从运行中的 Trae 进程提取数据库解密密钥
- **SQLCipher 解密**：支持 AES-256-CBC + HMAC-SHA512 页面级解密
- **Markdown 导出**：按项目分类导出会话历史
- **增量导出**：基于索引跳过已导出的会话
- **系统托盘**：关闭窗口后最小化到托盘后台运行

## 使用方法

1. 启动 Trae History Exporter
2. 点击"自动扫描"查找本地数据库并提取密钥
3. 选择导出目录
4. 点击"开始导出"
5. 导出完成后可打开输出目录查看 Markdown 文件

## 技术栈

- Tauri 2.x
- React + TypeScript
- Tailwind CSS
- Rust

## 开发

```bash
pnpm install
pnpm tauri dev
```

## 构建

```bash
pnpm tauri build
```

产物在 `src-tauri/target/release/bundle/`（NSIS 安装包与 MSI）。

## 许可证

[MIT](LICENSE) © 薛定喵君
