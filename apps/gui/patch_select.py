import io

p = 'src/views/Browse.tsx'
s = io.open(p, encoding='utf-8').read()

def rep(old, new):
    global s
    assert old in s, 'NOT FOUND: ' + old[:70]
    s = s.replace(old, new, 1)

# 1. anchorRef
rep('''  const dragRef = useRef<{ x: number; y: number; additive: boolean } | null>(null);
  const suppressClickRef = useRef(false);''',
'''  const dragRef = useRef<{ x: number; y: number; additive: boolean } | null>(null);
  const suppressClickRef = useRef(false);
  const anchorRef = useRef<string | null>(null); // Shift 范围选择的起点''')

# 2. 切归档清 anchor
rep('''    setCurrentDir("");
    setSelected(new Set());
    setQuery("");
  }, [archive.path]);''',
'''    setCurrentDir("");
    setSelected(new Set());
    setQuery("");
    anchorRef.current = null;
  }, [archive.path]);''')

# 3. Ctrl+A
rep('''      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c") {
        if (selected.size === 0) return;
        e.preventDefault();
        onCopy([...selected]);
        return;
      }''',
'''      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
        e.preventDefault();
        setSelected(new Set(rows.map((r) => r.path)));
        anchorRef.current = rows[0]?.path ?? null;
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c") {
        if (selected.size === 0) return;
        e.preventDefault();
        onCopy([...selected]);
        return;
      }''')
rep('''  }, [selected, onCopy, onOpenEntry, onPreview, previewOpen, currentDir, goUp, pendingAdd, confirmDelete, menu, onClose]);''',
'''  }, [selected, rows, onCopy, onOpenEntry, onPreview, previewOpen, currentDir, goUp, pendingAdd, confirmDelete, menu, onClose]);''')

# 4. 删 toggleAll
rep('''  function toggleAll() {
    if (rows.length === 0) return;
    const allChecked = rows.every((r) => selected.has(r.path));
    setSelected((prev) => {
      const next = new Set(prev);
      for (const r of rows) {
        if (allChecked) next.delete(r.path);
        else next.add(r.path);
      }
      return next;
    });
  }

''', '')

# 5. 行单击处理
rep('''  // 列表按下：左键在行区域按下即开始跟踪；移动超过阈值才算拉选，否则保留单击行为
  function onListMouseDown(e: React.MouseEvent) {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement;
    if (target.closest("button, input, select")) return; // 复选框仍走原来的切换''',
'''  /// 行单击：Ctrl 切换、Shift 范围选、普通单击单选（文件夹则进入）
  function onRowClick(e: React.MouseEvent, row: Row) {
    if (suppressClickRef.current) return;
    if (e.ctrlKey || e.metaKey) {
      toggle(row.path);
      anchorRef.current = row.path;
      return;
    }
    if (e.shiftKey) {
      const anchor = anchorRef.current;
      const i = rows.findIndex((r) => r.path === anchor);
      const j = rows.findIndex((r) => r.path === row.path);
      if (i >= 0 && j >= 0) {
        const lo = Math.min(i, j);
        const hi = Math.max(i, j);
        setSelected(new Set(rows.slice(lo, hi + 1).map((r) => r.path)));
      } else {
        setSelected(new Set([row.path]));
        anchorRef.current = row.path;
      }
      return;
    }
    if (row.is_dir && row.enterDir) {
      enterDir(row.enterDir);
      return;
    }
    setSelected(new Set([row.path]));
    anchorRef.current = row.path;
  }

  // 列表按下：左键在行区域按下即开始跟踪；移动超过阈值才算拉选，否则保留单击行为
  function onListMouseDown(e: React.MouseEvent) {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement;
    if (target.closest("button, input, select")) return;''')

# 6. 表头去复选框列
rep('''        <div className="grid grid-cols-[34px_1fr_110px_110px] gap-2 bg-[var(--surface-2)] px-3 py-2.5 text-[11.5px] font-medium text-faint">
          <button
            onClick={(e) => {
              e.stopPropagation();
              toggleAll();
            }}
            className="text-left hover:text-ink"
            title={t("browse.selectAll")}
          >
            ☑
          </button>
          <span>{t("browse.name")}</span>''',
'''        <div className="grid grid-cols-[1fr_110px_110px] gap-2 bg-[var(--surface-2)] px-3 py-2.5 text-[11.5px] font-medium text-faint">
          <span>{t("browse.name")}</span>''')

# 7. 行去复选框
rep('''                  onClick={() => {
                    if (suppressClickRef.current) return;
                    r.is_dir && r.enterDir ? enterDir(r.enterDir) : toggle(r.path);
                  }}
                  onDoubleClick={() => {
                    if (suppressClickRef.current) return;
                    onOpenEntry(r.path);
                  }}
                  onContextMenu={(e) => onRowContext(e, r)}
                  className={`grid cursor-pointer grid-cols-[34px_1fr_110px_110px] items-center gap-2 rounded-lg px-3 py-2 text-[12.5px] transition-colors duration-150 ${
                    checked ? "bg-[var(--brand-soft)]" : "hover:bg-[var(--surface-2)]"
                  }`}
                >
                  <button
                    onClick={(e) => {
                      e.stopPropagation();
                      toggle(r.path);
                    }}
                    onContextMenu={(e) => onRowContext(e, r)}
                    className={checked ? "text-brand" : "text-faint"}
                    title={t("browse.selectAll")}
                  >
                    {checked ? "☑" : "☐"}
                  </button>
                  <span className="flex min-w-0 items-center gap-2" title={r.searchHit ? r.name : undefined}>''',
'''                  onClick={(e) => onRowClick(e, r)}
                  onDoubleClick={() => {
                    if (suppressClickRef.current) return;
                    onOpenEntry(r.path);
                  }}
                  onContextMenu={(e) => onRowContext(e, r)}
                  className={`grid cursor-pointer grid-cols-[1fr_110px_110px] items-center gap-2 rounded-lg px-3 py-2 text-[12.5px] transition-colors duration-150 ${
                    checked ? "bg-[var(--brand-soft)]" : "hover:bg-[var(--surface-2)]"
                  }`}
                >
                  <span className="flex min-w-0 items-center gap-2" title={r.searchHit ? r.name : undefined}>''')

io.open(p, 'w', encoding='utf-8', newline='').write(s)
print('Browse selection model updated')

# i18n
p = 'src/i18n.ts'
s = io.open(p, encoding='utf-8').read()
zh_old = '按住鼠标左键拖动可框选多个条目（再拉一次取消勾选，Shift+拖动追加）；勾选后按 Ctrl+C 或点「复制到剪贴板」，即可在资源管理器 Ctrl+V 粘贴（暂存 5 分钟后清理）；空格预览、双击/回车打开、Esc 关闭归档'
zh_new = '单击选中，Ctrl+单击切换，Shift+单击范围选，鼠标拖动框选，Ctrl+A 全选；Ctrl+C 复制到剪贴板后可在资源管理器 Ctrl+V 粘贴；空格预览、双击/回车打开、Esc 关闭'
assert zh_old in s
s = s.replace(zh_old, zh_new, 1)
en_old = 'Drag to select multiple items (drag again to deselect; Shift+drag to add). Press Ctrl+C or click Copy to clipboard, then press Ctrl+V in Explorer (staged files expire after 5 minutes); double-click/Enter to open, Esc to close'
en_new = 'Click to select, Ctrl+click to toggle, Shift+click for range, drag to marquee, Ctrl+A to select all. Ctrl+C copies to clipboard for Ctrl+V in Explorer; Space to preview, double-click/Enter to open, Esc to close'
assert en_old in s
s = s.replace(en_old, en_new, 1)
io.open(p, 'w', encoding='utf-8', newline='').write(s)
print('i18n ok')
