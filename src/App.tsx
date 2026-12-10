import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./App.css";

type SwitchMode = "junction" | "direct";

interface JdkInfo {
  id: string;
  path: string;
  version: string;
  major: number;
  vendor: string;
  arch: string;
  isJdk: boolean;
  source: string;
  isCurrent: boolean;
}

interface Config {
  mode: SwitchMode;
  currentId: string | null;
  junctionPath: string;
  scanDirs: string[];
  ignoredPaths: string[];
  autoLaunch: boolean;
}

interface SwitchReport {
  mode: SwitchMode;
  message: string;
  warning: string | null;
  needAdmin: boolean;
  elevated: boolean;
}

interface Notice {
  kind: "ok" | "warn" | "error";
  text: string;
  action?: "elevate";
}

function Spinner({ size = 12 }: { size?: number }) {
  return <span className="spinner" style={{ width: size, height: size }} />;
}

function App() {
  const [jdks, setJdks] = useState<JdkInfo[]>([]);
  const [config, setConfig] = useState<Config | null>(null);
  const [javaHome, setJavaHome] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [elevated, setElevated] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);
  const [showSettings, setShowSettings] = useState(false);
  const [draft, setDraft] = useState<Config | null>(null);

  async function refresh() {
    setLoading(true);
    const started = Date.now();
    try {
      const [list, cfg, home, admin] = await Promise.all([
        invoke<JdkInfo[]>("scan_jdks"),
        invoke<Config>("get_config"),
        invoke<string | null>("get_java_home"),
        invoke<boolean>("is_elevated"),
      ]);
      setJdks(list);
      setConfig(cfg);
      setJavaHome(home);
      setElevated(admin);
    } catch (err) {
      setNotice({ kind: "error", text: String(err) });
    } finally {
      // 扫描通常几十毫秒，保证遮罩至少展示一段时间，动画不会一闪而过
      const elapsed = Date.now() - started;
      const remain = Math.max(0, 620 - elapsed);
      window.setTimeout(() => setLoading(false), remain);
    }
  }

  useEffect(() => {
    refresh();
    const unlisten = listen<JdkInfo[]>("jdks-updated", (event) => {
      setJdks(event.payload);
    });
    const unlistenErr = listen<string>("switch-error", (event) => {
      setNotice({ kind: "error", text: event.payload });
    });
    return () => {
      unlisten.then((f) => f());
      unlistenErr.then((f) => f());
    };
  }, []);

  async function handleSwitch(jdk: JdkInfo) {
    if (jdk.isCurrent) return;
    setBusyId(jdk.id);
    setNotice(null);
    try {
      const report = await invoke<SwitchReport>("set_default", { id: jdk.id });
      setNotice({
        kind: report.warning ? "warn" : "ok",
        text: report.warning ? `${report.message}｜${report.warning}` : report.message,
        action: report.needAdmin ? "elevate" : undefined,
      });
      await refresh();
    } catch (err) {
      setNotice({ kind: "error", text: String(err) });
    } finally {
      setBusyId(null);
    }
  }

  async function restartAsAdmin() {
    try {
      await invoke("restart_as_admin");
    } catch (err) {
      setNotice({ kind: "error", text: String(err) });
    }
  }

  async function handleOpen(path: string) {
    try {
      await invoke("open_in_explorer", { path });
    } catch (err) {
      setNotice({ kind: "error", text: String(err) });
    }
  }

  async function copyPath(path: string) {
    try {
      await navigator.clipboard.writeText(path);
      setNotice({ kind: "ok", text: `已复制路径：${path}` });
    } catch {
      setNotice({ kind: "error", text: "复制失败，请手动选择路径复制" });
    }
  }

  function openSettings() {
    if (!config) return;
    setDraft(JSON.parse(JSON.stringify(config)));
    setShowSettings(true);
  }

  async function saveSettings() {
    if (!draft) return;
    setSaving(true);
    try {
      const saved = await invoke<Config>("save_config", { config: draft });
      setConfig(saved);
      setShowSettings(false);
      setNotice({ kind: "ok", text: "设置已保存" });
      await refresh();
    } catch (err) {
      setNotice({ kind: "error", text: String(err) });
    } finally {
      setSaving(false);
    }
  }

  const stats = useMemo(() => {
    const jdkCount = jdks.filter((j) => j.isJdk).length;
    return { total: jdks.length, jdkCount };
  }, [jdks]);

  const current = useMemo(() => jdks.find((j) => j.isCurrent), [jdks]);

  return (
    <div className="app">
      <header className="masthead">
        <div className="brand">
          <h1>JDK Manager</h1>
          <span className="brand-meta mono">
            {stats.total} 运行时 · {stats.jdkCount} JDK
          </span>
        </div>
        <div className="masthead-actions">
          <button className="btn btn-primary" onClick={refresh} disabled={loading}>
            重新扫描
          </button>
          <button className="btn btn-ghost" onClick={openSettings} disabled={!config}>
            设置
          </button>
        </div>
      </header>

      <section className="statusbar">
        <div className="status-current">
          <span className="eyebrow">当前版本</span>
          {current ? (
            <div className="current-line">
              <span className="current-num">{current.version}</span>
              <span className="current-vendor">
                {current.vendor} · {current.arch} · {current.isJdk ? "JDK" : "JRE"}
              </span>
            </div>
          ) : (
            <div className="current-line">
              <span className="current-num muted">未识别</span>
            </div>
          )}
        </div>

        <dl className="status-facts">
          <div className="fact fact-wide">
            <dt>JAVA_HOME</dt>
            <dd className="mono" title={javaHome ?? undefined}>
              {javaHome ?? "未设置"}
            </dd>
          </div>
          <div className="fact">
            <dt>模式</dt>
            <dd>{config?.mode === "direct" ? "直连" : "Junction"}</dd>
          </div>
          <div className="fact">
            <dt>权限</dt>
            <dd className={elevated ? "live" : ""}>{elevated ? "管理员" : "普通"}</dd>
          </div>
        </dl>
      </section>

      {notice && (
        <div className="scrim" onClick={() => setNotice(null)}>
          <div
            className={`dialog dialog-${notice.kind}`}
            role="alertdialog"
            aria-live="assertive"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="dialog-head">
              <i className="dialog-mark" />
              <h3>
                {notice.kind === "ok"
                  ? "切换完成"
                  : notice.kind === "warn"
                    ? "切换完成，但需要处理"
                    : "操作失败"}
              </h3>
            </div>
            <p className="dialog-body">{notice.text}</p>
            <div className="dialog-actions">
              {notice.action === "elevate" && (
                <button className="btn btn-ghost" onClick={restartAsAdmin}>
                  以管理员身份重启
                </button>
              )}
              <button className="btn btn-primary" onClick={() => setNotice(null)} autoFocus>
                知道了
              </button>
            </div>
          </div>
        </div>
      )}

      <main className="ledger">
        {loading && jdks.length === 0 && (
          <div className="empty">
            <Spinner size={22} />
            <p>正在扫描本地 JDK…</p>
          </div>
        )}
        {!loading && jdks.length === 0 && (
          <div className="empty">
            <p className="empty-title">未发现 JDK</p>
            <p className="empty-hint">在「设置」里添加扫描目录，然后重新扫描。</p>
          </div>
        )}

        {jdks.map((jdk, index) => (
          <article
            key={jdk.id}
            className={`row row-in ${jdk.isCurrent ? "row-live" : ""}`}
            style={{ animationDelay: `${90 + Math.min(index, 10) * 32}ms` }}
          >
            <div className="row-major">{jdk.major}</div>
            <div className="row-body">
              <div className="row-head">
                <span className="row-version">{jdk.version}</span>
                <span className="row-vendor">{jdk.vendor}</span>
                <span className="row-sep">·</span>
                <span className="row-meta">{jdk.arch}</span>
                <span className="row-sep">·</span>
                <span className="row-meta">{jdk.isJdk ? "JDK" : "JRE"}</span>
                {jdk.isCurrent && (
                  <span className="live-flag">
                    <i className="led" />
                    当前
                  </span>
                )}
              </div>
              <div className="row-path mono" title={jdk.path}>
                {jdk.path}
              </div>
            </div>
            <div className="row-actions">
              <button
                className="btn btn-small"
                disabled={jdk.isCurrent || busyId === jdk.id}
                onClick={() => handleSwitch(jdk)}
              >
                {busyId === jdk.id ? (
                  <>
                    <Spinner /> 切换中
                  </>
                ) : jdk.isCurrent ? (
                  "使用中"
                ) : (
                  "设为默认"
                )}
              </button>
              <button className="btn btn-quiet btn-small" onClick={() => handleOpen(jdk.path)}>
                打开
              </button>
              <button className="btn btn-quiet btn-small" onClick={() => copyPath(jdk.path)}>
                复制
              </button>
            </div>
          </article>
        ))}
      </main>

      <footer className="foot">
        切换后需要重开终端或 IDE 才会生效
      </footer>

      {showSettings && draft && (
        <div className="scrim" onClick={() => setShowSettings(false)}>
          <div className="sheet" onClick={(e) => e.stopPropagation()}>
            <div className="sheet-head">
              <h2>设置</h2>
              <button
                className="icon-btn"
                aria-label="关闭设置"
                onClick={() => setShowSettings(false)}
              >
                ×
              </button>
            </div>

            <div className="field">
              <span className="eyebrow">切换模式</span>
              <div className="segmented">
                <button
                  className={`seg ${draft.mode === "junction" ? "seg-on" : ""}`}
                  onClick={() => setDraft({ ...draft, mode: "junction" })}
                >
                  <span className="seg-title">Junction</span>
                  <span className="seg-note">JAVA_HOME 指向链接目录</span>
                </button>
                <button
                  className={`seg ${draft.mode === "direct" ? "seg-on" : ""}`}
                  onClick={() => setDraft({ ...draft, mode: "direct" })}
                >
                  <span className="seg-title">直连</span>
                  <span className="seg-note">JAVA_HOME 指向真实路径</span>
                </button>
              </div>
            </div>

            <div className="field">
              <label className="eyebrow" htmlFor="junction-path">
                Junction 路径
              </label>
              <input
                id="junction-path"
                className="input mono"
                value={draft.junctionPath}
                disabled={draft.mode !== "junction"}
                onChange={(e) => setDraft({ ...draft, junctionPath: e.target.value })}
              />
            </div>

            <div className="field">
              <label className="eyebrow" htmlFor="scan-dirs">
                附加扫描目录（每行一个）
              </label>
              <textarea
                id="scan-dirs"
                className="input mono"
                rows={3}
                value={draft.scanDirs.join("\n")}
                onChange={(e) =>
                  setDraft({
                    ...draft,
                    scanDirs: e.target.value
                      .split("\n")
                      .map((s) => s.trim())
                      .filter(Boolean),
                  })
                }
              />
            </div>

            <div className="field">
              <label className="eyebrow" htmlFor="ignored-paths">
                忽略路径前缀（每行一个）
              </label>
              <textarea
                id="ignored-paths"
                className="input mono"
                rows={2}
                value={draft.ignoredPaths.join("\n")}
                onChange={(e) =>
                  setDraft({
                    ...draft,
                    ignoredPaths: e.target.value
                      .split("\n")
                      .map((s) => s.trim())
                      .filter(Boolean),
                  })
                }
              />
            </div>

            <div className="sheet-actions">
              <button className="btn btn-ghost" onClick={() => setShowSettings(false)} disabled={saving}>
                取消
              </button>
              <button className="btn btn-primary" onClick={saveSettings} disabled={saving}>
                {saving ? (
                  <>
                    <Spinner /> 保存中
                  </>
                ) : (
                  "保存"
                )}
              </button>
            </div>
          </div>
        </div>
      )}

      {loading && (
        <div className="loading-mask">
          <div className="loading-stack">
            <Spinner size={34} />
            <span>正在扫描本地 JDK…</span>
          </div>
        </div>
      )}
    </div>
  );
}

export default App;
