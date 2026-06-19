import { useState, useEffect, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

const appWindow = getCurrentWindow();

// ======== 类型定义 ========

interface DatabaseInfo {
  path: string;
  exists: boolean;
  edition: string;
}

interface DetectResult {
  db_path: DatabaseInfo;
  key: string | null;
  error: string | null;
}

interface DecryptStats {
  total_pages: number;
  decrypted_bytes: number;
  elapsed_secs: number;
  output_path: string;
}

interface ExportStats {
  total_sessions: number;
  exported: number;
  skipped: number;
  project_count: number;
  elapsed_secs: number;
  output_dir: string;
  projects: ProjectSummary[];
}

interface ProjectSummary {
  name: string;
  count: number;
}

type Phase = "idle" | "scanning" | "ready" | "decrypting" | "exporting" | "done" | "error";

interface Toast {
  id: number;
  message: string;
  type: "success" | "error" | "info";
}

// ======== 主应用组件 ========

function App() {
  const [dbPath, setDbPath] = useState("");
  const [dbFound, setDbFound] = useState<boolean | null>(null);
  const [dbEdition, setDbEdition] = useState("");
  const [encKey, setEncKey] = useState<string | null>(null);
  const [outputDir, setOutputDir] = useState("");
  const [phase, setPhase] = useState<Phase>("idle");
  const [phaseMessage, setPhaseMessage] = useState("");
  const [scanning, setScanning] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [exportProgress, setExportProgress] = useState({ current: 0, total: 0, pct: 0 });
  const [exportStats, setExportStats] = useState<ExportStats | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [errorMsg, setErrorMsg] = useState("");
  const [skipExported, setSkipExported] = useState(true);
  const [groupByProject, setGroupByProject] = useState(true);

  // Toast 管理
  const addToast = useCallback((message: string, type: Toast["type"] = "info") => {
    const id = Date.now();
    setToasts((prev) => [...prev, { id, message, type }]);
    setTimeout(() => setToasts((prev) => prev.filter((t) => t.id !== id)), 3000);
  }, []);

  // 自动检测数据库路径
  const handleAutoScan = useCallback(async () => {
    setScanning(true);
    setPhase("scanning");
    setPhaseMessage("正在自动检测本地 Trae 数据库...");
    setDbFound(null);
    setErrorMsg("");

    try {
      const dbInfo: DatabaseInfo = await invoke("detect_database");
      setDbPath(dbInfo.path);
      setDbFound(dbInfo.exists);
      setDbEdition(dbInfo.edition);

      if (dbInfo.exists) {
        setPhase("ready");
        setPhaseMessage(`已找到 ${dbInfo.edition} 数据库`);
        addToast(`已找到 ${dbInfo.edition} 数据库`, "success");
        await handleExtractKey(dbInfo.path);
      } else {
        setPhase("idle");
        setPhaseMessage("");
        addToast("未找到数据库文件，请手动选择路径", "error");
      }
    } catch (e) {
      setPhase("error");
      setPhaseMessage("自动检测失败");
      setErrorMsg(String(e));
      addToast(`自动检测失败: ${e}`, "error");
    } finally {
      setScanning(false);
    }
  }, [addToast]);

  // 提取密钥
  const handleExtractKey = useCallback(
    async (path: string) => {
      try {
        const result: DetectResult = await invoke("extract_key", { path });
        if (result.key) {
          setEncKey(result.key);
          await invoke("save_key", { key: result.key });
          addToast("密钥已提取并缓存", "success");
        } else if (result.error) {
          addToast(`密钥提取提示: ${result.error}`, "info");
        }
      } catch (e) {
        addToast(`密钥提取失败: ${e}`, "error");
      }
    },
    [addToast]
  );

  // 手动浏览数据库文件
  const handleBrowseDb = useCallback(async () => {
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const selected = await open({
        multiple: false,
        filters: [{ name: "Database", extensions: ["db"] }],
      });
      if (selected) {
        setDbPath(selected);
        setDbFound(true);
        setPhase("ready");
        setPhaseMessage("已指定数据库路径");
        await invoke("save_db_path", { path: selected });
        await handleExtractKey(selected);
      }
    } catch (e) {
      addToast(`文件对话框: ${e}`, "error");
    }
  }, [addToast, handleExtractKey]);

  // 选择输出目录
  const handleBrowseOutput = useCallback(async () => {
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const selected = await open({ directory: true, multiple: false });
      if (selected) {
        setOutputDir(selected);
        await invoke("save_output_dir", { dir: selected });
      }
    } catch (e) {
      addToast(`选择目录: ${e}`, "error");
    }
  }, [addToast]);

  // 开始导出
  const handleStartExport = useCallback(async () => {
    if (!dbPath || !outputDir) {
      addToast("请先选择数据库路径和输出目录", "error");
      return;
    }

    setExporting(true);
    setExportStats(null);
    setErrorMsg("");
    setExportProgress({ current: 0, total: 0, pct: 0 });

    try {
      setPhase("decrypting");
      setPhaseMessage("正在解密数据库...");

      const decryptedPath = `${outputDir}/.decrypted.db`;
      const decryptStats: DecryptStats = await invoke("decrypt_database_cmd", {
        encKeyHex: encKey || "",
        encryptedPath: dbPath,
        outputPath: decryptedPath,
      });

      addToast(
        `解密完成: ${decryptStats.total_pages} 页, ${(decryptStats.decrypted_bytes / 1024 / 1024).toFixed(1)} MB`,
        "success"
      );

      setPhase("exporting");
      setPhaseMessage("正在导出会话历史...");

      const stats: ExportStats = await invoke("export_all_cmd", {
        decryptedDbPath: decryptedPath,
        outputDir,
        force: false,
      });

      setExportStats(stats);
      setExportProgress({ current: stats.exported, total: stats.total_sessions, pct: 100 });
      setPhase("done");
      setPhaseMessage("导出完成");

      addToast(
        `导出完成: ${stats.exported} 个会话, ${stats.project_count} 个项目`,
        "success"
      );
    } catch (e) {
      setPhase("error");
      setPhaseMessage("导出失败");
      setErrorMsg(String(e));
      addToast(`导出失败: ${e}`, "error");
    } finally {
      setExporting(false);
    }
  }, [dbPath, outputDir, encKey, addToast]);

  // 打开输出目录
  const handleOpenOutputDir = useCallback(async () => {
    try {
      const { openPath } = await import("@tauri-apps/plugin-opener");
      if (exportStats) {
        await openPath(exportStats.output_dir);
      } else if (outputDir) {
        await openPath(outputDir);
      }
    } catch (e) {
      addToast(`打开目录失败: ${e}`, "error");
    }
  }, [exportStats, outputDir, addToast]);

  // 页面加载时恢复缓存
  useEffect(() => {
    (async () => {
      try {
        const cachedPath: string | null = await invoke("get_cached_db_path");
        if (cachedPath) {
          setDbPath(cachedPath);
          setDbFound(true);
          setPhase("ready");
        }
        const cachedOutput: string | null = await invoke("get_output_dir");
        if (cachedOutput) setOutputDir(cachedOutput);
        const cachedKey: string | null = await invoke("get_cached_key");
        if (cachedKey) setEncKey(cachedKey);
      } catch {
        // 忽略初始化加载错误
      }
    })();
  }, []);

  // ======== 数据流状态 ========
  const isFlowing = phase === "decrypting" || phase === "exporting";
  const isComplete = phase === "done";

  // ======== 统计默认值（设计稿要求常驻显示） ========
  const statProjects = exportStats?.project_count ?? 0;
  const statNew = exportStats?.exported ?? 0;
  const statSkipped = exportStats?.skipped ?? 0;
  const statTotal = exportStats?.total_sessions ?? 0;

  // ======== 渲染 ========

  return (
    <div className="h-screen flex flex-col bg-bg select-none">
      {/* ========== Tauri 标题栏 ========== */}
      <header className="h-10 flex items-center shrink-0 border-b border-border bg-surface/80">
        {/* 左侧拖动区域（覆盖到按钮前） */}
        <div
          className="flex-1 flex items-center gap-2 h-full px-4"
          data-tauri-drag-region
        >
          {/* 数据流图标（标题栏专用） */}
          <svg className="w-4 h-4 text-accent shrink-0" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2}>
            <path strokeLinecap="round" strokeLinejoin="round" d="M8 7h12m0 0l-4-4m4 4l-4 4m0 6H4m0 0l4 4m-4-4l4-4" />
          </svg>
          <h1 className="text-sm font-semibold text-text-primary tracking-tight">
            Trae History Exporter
          </h1>
        </div>

        {/* 窗口控制按钮组（不可拖动） */}
        <div
          className="flex items-center h-full shrink-0"
          data-tauri-no-drag-region
        >
          {/* 设置 */}
          <button
            onClick={() => setSettingsOpen(true)}
            className="w-9 h-full flex items-center justify-center text-text-muted hover:text-text-primary hover:bg-surface-elevated transition-colors"
            title="设置"
          >
            <svg className="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2}>
              <path strokeLinecap="round" strokeLinejoin="round" d="M10.325 4.317c.426-1.756 2.924-1.756 3.35 0a1.724 1.724 0 002.573 1.066c1.543-.94 3.31.826 2.37 2.37a1.724 1.724 0 001.066 2.573c1.756.426 1.756 2.924 0 3.35a1.724 1.724 0 00-1.066 2.573c.94 1.543-.826 3.31-2.37 2.37a1.724 1.724 0 00-2.573 1.066c-.426 1.756-2.924 1.756-3.35 0a1.724 1.724 0 00-2.573-1.066c-1.543.94-3.31-.826-2.37-2.37a1.724 1.724 0 00-1.066-2.573c-1.756-.426-1.756-2.924 0-3.35a1.724 1.724 0 001.066-2.573c-.94-1.543.826-3.31 2.37-2.37.996.608 2.296.07 2.572-1.065z" />
              <path strokeLinecap="round" strokeLinejoin="round" d="M15 12a3 3 0 11-6 0 3 3 0 016 0z" />
            </svg>
          </button>

          {/* 最小化 */}
          <button
            onClick={() => appWindow.minimize()}
            className="w-11 h-full flex items-center justify-center text-text-muted hover:text-text-primary hover:bg-surface-elevated transition-colors"
            title="最小化"
          >
            <svg className="w-3 h-3" fill="none" stroke="currentColor" viewBox="0 0 24 24">
              <path strokeLinecap="round" strokeWidth="2" d="M20 12H4" />
            </svg>
          </button>

          {/* 最大化/还原 */}
          <button
            onClick={() => appWindow.toggleMaximize()}
            className="w-11 h-full flex items-center justify-center text-text-muted hover:text-text-primary hover:bg-surface-elevated transition-colors"
            title="最大化"
          >
            <svg className="w-3 h-3" fill="none" stroke="currentColor" viewBox="0 0 24 24">
              <rect x="4" y="4" width="16" height="16" rx="1" strokeWidth="2" />
            </svg>
          </button>

          {/* 关闭（隐藏到托盘） */}
          <button
            onClick={async () => {
              try {
                await appWindow.hide();
              } catch (e) {
                console.error("隐藏窗口失败:", e);
              }
            }}
            className="w-11 h-full flex items-center justify-center text-text-muted hover:text-white hover:bg-danger transition-colors"
            title="关闭到托盘"
          >
            <svg className="w-3 h-3" fill="none" stroke="currentColor" viewBox="0 0 24 24">
              <path strokeLinecap="round" strokeWidth="2" d="M6 18L18 6M6 6l12 12" />
            </svg>
          </button>
        </div>
      </header>

      {/* ========== 主体内容 ========== */}
      <main className="flex-1 overflow-y-auto px-6 py-5 space-y-4" style={{ maxWidth: 880, margin: "0 auto", width: "100%" }}>
        {/* ======== 数据流轨道 ======== */}
        <section
          className={`bg-surface rounded-xl border transition-all duration-500 ${
            isFlowing
              ? "border-accent/30 opacity-100"
              : isComplete
                ? "border-success/30 opacity-100"
                : "border-border opacity-60"
          }`}
          style={{ padding: 16 }}
        >
          <div className="flex items-center justify-between mb-3">
            <span className="text-xs font-medium text-text-secondary uppercase tracking-wider">数据流</span>
            <span
              className={`text-xs font-mono transition-colors ${
                isFlowing ? "text-accent" : isComplete ? "text-success" : "text-text-muted"
              }`}
            >
              {isFlowing ? "处理中..." : isComplete ? "导出完成" : "等待开始"}
            </span>
          </div>

          {/* 轨道 */}
          <div className="relative px-8 py-2">
            {/* 背景轨道线 */}
            <div
              className={`absolute top-1/2 left-8 right-8 h-0.5 -translate-y-1/2 rounded-full transition-all duration-500 ${
                isFlowing
                  ? "bg-gradient-to-r from-accent-dim via-accent to-accent-dim"
                  : isComplete
                    ? "bg-gradient-to-r from-success to-success"
                    : "bg-border"
              }`}
              style={
                isFlowing
                  ? { boxShadow: "0 0 12px rgba(34, 211, 238, 0.3)" }
                  : isComplete
                    ? { boxShadow: "0 0 12px rgba(52, 211, 153, 0.3)" }
                    : {}
              }
            />

            {/* 流动粒子 */}
            {isFlowing && (
              <div className="absolute inset-0 px-8 pointer-events-none overflow-hidden">
                {[0, 1, 2, 3].map((i) => (
                  <div
                    key={i}
                    className="flow-particle"
                    style={{
                      position: "absolute",
                      top: "50%",
                      width: 8,
                      height: 8,
                      background: "#22D3EE",
                      borderRadius: "50%",
                      transform: "translate(-50%, -50%)",
                      boxShadow: "0 0 8px #22D3EE, 0 0 16px #22D3EE",
                      opacity: 0,
                      left: 0,
                      animation: `moveParticle 2.4s ease-in-out infinite`,
                      animationDelay: `${i * 0.6}s`,
                    }}
                  />
                ))}
              </div>
            )}

            {/* 阶段节点 */}
            <div className="relative flex justify-between" style={{ marginLeft: -6, marginRight: -6 }}>
              {["扫描", "解密", "分类", "写入"].map((label) => (
                <div key={label} className="flex flex-col items-center gap-1.5">
                  <div
                    className={`w-2.5 h-2.5 rounded-full transition-all duration-400 ${
                      isComplete
                        ? "bg-success"
                        : isFlowing
                          ? "bg-accent"
                          : "bg-border"
                    }`}
                    style={isFlowing ? { boxShadow: "0 0 10px rgba(34, 211, 238, 0.5)" } : {}}
                  />
                  <span className="text-[10px] font-medium text-text-muted">{label}</span>
                </div>
              ))}
            </div>

            {/* DB / MD 标签 */}
            <div className="absolute top-1/2 left-0 -translate-y-1/2 -translate-x-1/2 w-7 h-7 rounded-md bg-surface-elevated border border-border flex items-center justify-center">
              <span className="text-[9px] font-bold font-mono text-text-secondary">DB</span>
            </div>
            <div className="absolute top-1/2 right-0 -translate-y-1/2 translate-x-1/2 w-7 h-7 rounded-md bg-surface-elevated border border-border flex items-center justify-center">
              <span className="text-[9px] font-bold font-mono text-text-secondary">MD</span>
            </div>
          </div>
        </section>

        {/* ======== Step 1: 数据库路径 ======== */}
        <section className="bg-surface rounded-xl border border-border" style={{ padding: 20 }}>
          <div className="flex items-center justify-between mb-4">
            <div className="flex items-center gap-2.5">
              <span className="w-6 h-6 rounded-full bg-surface-elevated border border-border flex items-center justify-center">
                <span className="text-xs font-semibold text-accent">1</span>
              </span>
              <h2 className="text-sm font-semibold text-text-primary">选择 Trae 数据库</h2>
            </div>
            <span
              className={`text-xs px-2 py-0.5 rounded-full ${
                dbFound === true
                  ? "bg-success/10 text-success"
                  : dbFound === false
                    ? "bg-danger/10 text-danger"
                    : "bg-surface-elevated text-text-muted"
              }`}
            >
              {dbFound === true ? "已找到" : dbFound === false ? "未找到" : "未扫描"}
            </span>
          </div>

          <div className="flex flex-col sm:flex-row gap-2">
            <div className="flex-1 relative">
              <div className="flex items-center gap-2 bg-surface-elevated rounded-lg border border-border px-3 py-2.5 text-xs font-mono text-text-secondary">
                <svg className="w-4 h-4 shrink-0 text-text-muted" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={1.5}>
                  <path strokeLinecap="round" strokeLinejoin="round" d="M20.25 7.5l-.625 10.632a2.25 2.25 0 01-2.247 2.118H6.622a2.25 2.25 0 01-2.247-2.118L3.75 7.5m8.25 3v6.75m0 0l-3-3m3 3l3-3M3.375 7.5h17.25c.621 0 1.125-.504 1.125-1.125v-1.5c0-.621-.504-1.125-1.125-1.125H3.375c-.621 0-1.125.504-1.125 1.125v1.5c0 .621.504 1.125 1.125 1.125z" />
                </svg>
                {dbPath ? (
                  <span className="text-text-primary truncate">{dbPath}</span>
                ) : (
                  <span className="text-text-muted">点击"自动扫描"查找本地数据库</span>
                )}
              </div>
            </div>
            <div className="flex gap-2 shrink-0">
              <button
                onClick={handleAutoScan}
                disabled={scanning}
                className="px-4 py-2.5 bg-surface-elevated border border-border rounded-lg text-xs font-medium text-text-primary hover:bg-[#334155] transition-colors disabled:opacity-50 flex items-center gap-1.5"
              >
                {scanning ? (
                  <>
                    <div className="spinner w-3.5 h-3.5" />
                    扫描中
                  </>
                ) : (
                  <>
                    <svg className="w-3.5 h-3.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2}>
                      <path strokeLinecap="round" strokeLinejoin="round" d="M21 21l-5.197-5.197m0 0A7.5 7.5 0 105.196 5.196a7.5 7.5 0 0010.607 10.607z" />
                    </svg>
                    自动扫描
                  </>
                )}
              </button>
              <button
                onClick={handleBrowseDb}
                className="px-4 py-2.5 bg-surface-elevated border border-border rounded-lg text-xs font-medium text-text-primary hover:bg-[#334155] transition-colors"
              >
                浏览
              </button>
            </div>
          </div>

          {dbEdition && dbFound && (
            <p className="mt-3 flex items-center gap-1.5 text-xs text-text-muted">
              <span className="w-1.5 h-1.5 rounded-full bg-success" />
              版本: {dbEdition} {encKey ? "· 密钥已提取" : "· 密钥未提取"}
            </p>
          )}

          {/* 权限警告 */}
          <div className="mt-3 flex items-start gap-2 text-xs text-warning">
            <svg className="w-4 h-4 shrink-0 mt-0.5" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2}>
              <path strokeLinecap="round" strokeLinejoin="round" d="M12 9v2m0 4h.01m-6.938 4h13.856c1.54 0 2.502-1.667 1.732-3L13.732 4c-.77-1.333-2.694-1.333-3.464 0L3.34 16c-.77 1.333.192 3 1.732 3z" />
            </svg>
            <span>扫描进程内存需要管理员权限，密钥仅用于本地解密，不会上传网络。</span>
          </div>
        </section>

        {/* ======== Step 2: 输出设置 ======== */}
        <section className="bg-surface rounded-xl border border-border" style={{ padding: 20 }}>
          <div className="flex items-center gap-2.5 mb-4">
            <span className="w-6 h-6 rounded-full bg-surface-elevated border border-border flex items-center justify-center">
              <span className="text-xs font-semibold text-accent">2</span>
            </span>
            <h2 className="text-sm font-semibold text-text-primary">输出设置</h2>
          </div>

          <div className="flex flex-col sm:flex-row gap-2 mb-4">
            <div className="flex-1">
              <div className="flex items-center gap-2 bg-surface-elevated rounded-lg border border-border px-3 py-2.5 text-xs font-mono text-text-secondary">
                <svg className="w-4 h-4 shrink-0 text-text-muted" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={1.5}>
                  <path strokeLinecap="round" strokeLinejoin="round" d="M2.25 12.75V12A2.25 2.25 0 014.5 9.75h15A2.25 2.25 0 0121.75 12v.75m-8.69-6.44l-2.12-2.12a1.5 1.5 0 00-1.061-.44H4.5A2.25 2.25 0 002.25 6v12a2.25 2.25 0 002.25 2.25h15A2.25 2.25 0 0021.75 18V9a2.25 2.25 0 00-2.25-2.25h-5.379a1.5 1.5 0 01-1.06-.44z" />
                </svg>
                {outputDir ? (
                  <span className="text-text-primary truncate">{outputDir}</span>
                ) : (
                  <span className="text-text-muted">选择导出目录</span>
                )}
              </div>
            </div>
            <button
              onClick={handleBrowseOutput}
              className="px-4 py-2.5 bg-surface-elevated border border-border rounded-lg text-xs font-medium text-text-primary hover:bg-[#334155] transition-colors shrink-0"
            >
              选择目录
            </button>
          </div>

          <div className="flex flex-wrap gap-4">
            <label className="flex items-center gap-2 cursor-pointer group">
              <input
                type="checkbox"
                checked={groupByProject}
                onChange={(e) => setGroupByProject(e.target.checked)}
                className="custom-checkbox appearance-none w-4 h-4 rounded border border-border bg-transparent checked:bg-accent checked:border-accent transition-colors cursor-pointer"
              />
              <span className="text-xs text-text-secondary group-hover:text-text-primary transition-colors">按项目分类</span>
            </label>
            <label className="flex items-center gap-2 cursor-pointer group">
              <input
                type="checkbox"
                checked={skipExported}
                onChange={(e) => setSkipExported(e.target.checked)}
                className="custom-checkbox appearance-none w-4 h-4 rounded border border-border bg-transparent checked:bg-accent checked:border-accent transition-colors cursor-pointer"
              />
              <span className="text-xs text-text-secondary group-hover:text-text-primary transition-colors">跳过已导出的会话</span>
            </label>
          </div>
        </section>

        {/* ======== Step 3: 开始导出 ======== */}
        <section className="bg-surface rounded-xl border border-border" style={{ padding: 20 }}>
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2.5">
              <span className="w-6 h-6 rounded-full bg-surface-elevated border border-border flex items-center justify-center">
                <span className="text-xs font-semibold text-accent">3</span>
              </span>
              <h2 className="text-sm font-semibold text-text-primary">开始导出</h2>
            </div>

            <button
              onClick={handleStartExport}
              disabled={exporting || !dbPath || !outputDir}
              className="btn-primary-gradient px-5 py-2.5 rounded-lg text-sm font-semibold text-bg disabled:opacity-40 disabled:cursor-not-allowed whitespace-nowrap flex items-center gap-2"
              style={
                !(exporting || !dbPath || !outputDir)
                  ? { boxShadow: "0 0 20px rgba(34, 211, 238, 0.25)" }
                  : {}
              }
            >
              {exporting ? (
                <>
                  <div className="spinner w-4 h-4 !border-bg/30 !border-t-bg" />
                  导出中...
                </>
              ) : (
                <>
                  <svg className="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2}>
                    <path strokeLinecap="round" strokeLinejoin="round" d="M3 16.5v2.25A2.25 2.25 0 005.25 21h13.5A2.25 2.25 0 0021 18.75V16.5M16.5 12L12 16.5m0 0L7.5 12m4.5 4.5V3" />
                  </svg>
                  开始导出
                </>
              )}
            </button>
          </div>
        </section>

        {/* ======== 导出进度 ======== */}
        <section className="bg-surface rounded-xl border border-border" style={{ padding: 20 }}>
          <div className="flex items-center justify-between mb-3">
            <div className="flex items-center gap-2">
              <h3 className="text-xs font-semibold text-text-secondary uppercase tracking-wider">导出进度</h3>
              <span className="text-xs font-mono text-accent">{exportProgress.pct}%</span>
            </div>
            <span className="text-xs font-mono text-text-secondary">
              {exportProgress.current} / {exportProgress.total || 0}
            </span>
          </div>
          <div className="h-2 bg-surface-elevated rounded-full overflow-hidden mb-3">
            <div
              className={`h-full rounded-full transition-all duration-300 ${
                phase === "done" ? "bg-success" : phase === "error" ? "bg-danger" : "progress-fill"
              }`}
              style={{ width: `${exportProgress.pct}%` }}
            />
          </div>
          <div className="flex items-center gap-2 text-xs">
            <span className="text-text-muted">当前:</span>
            <span className="font-mono text-text-secondary truncate">
              {phase === "idle" || phase === "ready"
                ? "等待开始"
                : phase === "done"
                  ? "所有会话已导出"
                  : phaseMessage}
            </span>
          </div>
        </section>

        {/* ======== 导出统计（常驻显示） ======== */}
        <section className="grid grid-cols-2 sm:grid-cols-4 gap-3">
          {[
            { label: "项目数", value: statProjects, color: "text-text-primary" },
            { label: "新增", value: statNew, color: "text-accent" },
            { label: "跳过", value: statSkipped, color: "text-warning" },
            { label: "总计", value: statTotal, color: "text-text-primary" },
          ].map(({ label, value, color }) => (
            <div key={label} className="bg-surface rounded-xl border border-border" style={{ padding: 16 }}>
              <div className={`text-3xl font-semibold font-mono ${color} mb-1`}>{value}</div>
              <div className="text-[11px] text-text-secondary uppercase tracking-wider">{label}</div>
            </div>
          ))}
        </section>

        {/* 错误信息 */}
        {errorMsg && (
          <div className="bg-danger/10 border border-danger/20 rounded-lg px-4 py-3 text-sm text-danger">
            {errorMsg}
          </div>
        )}

        {/* 项目明细 */}
        {exportStats && exportStats.projects.length > 0 && (
          <section className="bg-surface rounded-xl border border-border" style={{ padding: 20 }}>
            <h3 className="text-xs text-text-muted font-medium mb-2">各项目会话数</h3>
            <div className="space-y-1 max-h-40 overflow-y-auto">
              {exportStats.projects.slice(0, 20).map((p) => (
                <div key={p.name} className="flex items-center justify-between text-xs">
                  <span className="text-text-secondary truncate">{p.name}</span>
                  <span className="text-text-muted ml-2 shrink-0">{p.count}</span>
                </div>
              ))}
              {exportStats.projects.length > 20 && (
                <p className="text-xs text-text-muted text-center pt-1">
                  还有 {exportStats.projects.length - 20} 个项目...
                </p>
              )}
            </div>
          </section>
        )}

        {/* 打开目录 */}
        {exportStats && (
          <button
            onClick={handleOpenOutputDir}
            className="w-full px-3 py-2.5 bg-surface-elevated text-text-secondary text-sm rounded-lg hover:text-text-primary border border-border transition-colors flex items-center justify-center gap-2"
          >
            <svg className="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2}>
              <path strokeLinecap="round" strokeLinejoin="round" d="M2.25 12.75V12A2.25 2.25 0 014.5 9.75h15A2.25 2.25 0 0121.75 12v.75m-8.69-6.44l-2.12-2.12a1.5 1.5 0 00-1.061-.44H4.5A2.25 2.25 0 002.25 6v12a2.25 2.25 0 002.25 2.25h15A2.25 2.25 0 0021.75 18V9a2.25 2.25 0 00-2.25-2.25h-5.379a1.5 1.5 0 01-1.06-.44z" />
            </svg>
            打开输出目录
          </button>
        )}
      </main>

      {/* ========== 设置面板 ========== */}
      {settingsOpen && (
        <div
          className="fixed inset-0 bg-black/50 z-50 flex justify-end"
          onClick={() => setSettingsOpen(false)}
        >
          <div
            className="w-80 bg-surface h-full border-l border-border shadow-2xl flex flex-col animate-slide-in"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="flex items-center justify-between px-5 py-4 border-b border-border">
              <h2 className="text-sm font-semibold text-text-primary">设置</h2>
              <button
                onClick={() => setSettingsOpen(false)}
                className="w-7 h-7 flex items-center justify-center rounded-md text-text-muted hover:text-text-primary hover:bg-surface-elevated transition-colors"
              >
                <svg className="w-4 h-4" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth={2}>
                  <path strokeLinecap="round" strokeLinejoin="round" d="M6 18L18 6M6 6l12 12" />
                </svg>
              </button>
            </div>
            <div className="flex-1 overflow-y-auto p-5 space-y-5">
              {/* 密钥缓存 */}
              <div>
                <h3 className="text-xs font-semibold text-text-primary uppercase tracking-wider mb-2">密钥缓存</h3>
                <div className="bg-bg rounded-lg p-3 border border-border">
                  <div className="flex items-center justify-between">
                    <span className="text-sm text-text-secondary">
                      {encKey ? "已缓存密钥" : "无缓存密钥"}
                    </span>
                    <button
                      onClick={async () => {
                        await invoke("clear_cached_key");
                        setEncKey(null);
                        addToast("密钥缓存已清除", "info");
                      }}
                      className="text-xs text-danger hover:text-danger/80 transition-colors"
                    >
                      清除
                    </button>
                  </div>
                  {encKey && (
                    <p className="mt-1 text-xs text-text-muted font-mono break-all">
                      {encKey.slice(0, 16)}...{encKey.slice(-16)}
                    </p>
                  )}
                </div>
              </div>

              {/* 缓存路径 */}
              <div>
                <h3 className="text-xs font-semibold text-text-primary uppercase tracking-wider mb-2">数据库路径缓存</h3>
                <div className="bg-bg rounded-lg p-3 border border-border">
                  <div className="flex items-center justify-between">
                    <span className="text-sm text-text-secondary">{dbPath ? "已缓存路径" : "无缓存路径"}</span>
                    <button
                      onClick={async () => {
                        await invoke("save_db_path", { path: "" });
                        setDbPath("");
                        setDbFound(null);
                        setPhase("idle");
                        addToast("路径缓存已清除", "info");
                      }}
                      className="text-xs text-danger hover:text-danger/80 transition-colors"
                    >
                      清除
                    </button>
                  </div>
                  {dbPath && <p className="mt-1 text-xs text-text-muted break-all">{dbPath}</p>}
                </div>
              </div>

              {/* 关于 */}
              <div>
                <h3 className="text-xs font-semibold text-text-primary uppercase tracking-wider mb-2">关于</h3>
                <div className="bg-bg rounded-lg p-3 border border-border text-sm text-text-secondary space-y-1">
                  <p>Trae History Exporter v1.0.0</p>
                  <p className="text-xs text-text-muted">作者：薛定喵君</p>
                  <p className="text-xs text-text-muted">
                    本地导出 Trae AI IDE 会话历史为 Markdown 文件。所有操作仅在本地执行，数据不会上传。
                  </p>
                </div>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* ========== Toast ========== */}
      <div className="fixed bottom-4 right-4 space-y-2 z-50">
        {toasts.map((toast) => (
          <div
            key={toast.id}
            className={`px-4 py-2.5 rounded-lg shadow-lg text-sm font-medium animate-slide-up border ${
              toast.type === "success"
                ? "bg-success/10 text-success border-success/20"
                : toast.type === "error"
                  ? "bg-danger/10 text-danger border-danger/20"
                  : "bg-accent/10 text-accent border-accent/20"
            }`}
          >
            {toast.message}
          </div>
        ))}
      </div>
    </div>
  );
}

export default App;