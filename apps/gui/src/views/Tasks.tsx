import type { TaskUpdate } from "../api";
import { humanSize } from "../api";
import { t as tr } from "../i18n";
import { Button, Progress } from "../ui";

export default function Tasks({
  tasks,
  onCancel,
  onClear,
}: {
  tasks: TaskUpdate[];
  onCancel: (id: string) => void;
  onClear: () => void;
}) {
  const running = tasks.filter((t) => t.status === "running").length;

  return (
    <div className="mx-auto w-full max-w-3xl">
      <div className="mb-4 flex items-end justify-between">
        <div>
          <h1 className="text-[20px] font-medium tracking-tight">{tr("tasks.title")}</h1>
          <p className="mt-1 text-[12px] text-muted">
            {running > 0 ? tr("tasks.running", { n: running }) : tr("tasks.idle")}
          </p>
        </div>
        {tasks.some((t) => t.status !== "running") && (
          <Button variant="ghost" size="sm" onClick={onClear}>
            {tr("tasks.clear")}
          </Button>
        )}
      </div>

      {tasks.length === 0 ? (
        <div className="rounded-xl bg-surface px-4 py-12 text-center text-[12.5px] text-faint ring-1 ring-line">
          {tr("tasks.empty")}
        </div>
      ) : (
        <div className="space-y-2">
          {tasks.map((t) => {
            const pct = t.total > 0 ? Math.min(100, (t.done / t.total) * 100) : 0;
            const isDone = t.status !== "running";
            return (
              <div key={t.id} className="rounded-xl bg-surface px-4 py-3.5 ring-1 ring-line transition-colors duration-200 hover:bg-[var(--surface-2)]">
                <div className="mb-2 flex items-center justify-between gap-3">
                  <span className="min-w-0 flex-1 truncate text-[13px]">{t.title}</span>
                  <span
                    className={`shrink-0 text-[11.5px] ${
                      t.status === "failed"
                        ? "text-[var(--danger)]"
                        : t.status === "done"
                          ? "text-accent"
                          : "text-muted"
                    }`}
                  >
                    {tr(`tasks.status.${t.status}`, {}, )}
                  </span>
                </div>

                {t.status === "running" ? (
                  <>
                    <Progress done={t.done} total={t.total} />
                    <div className="mt-1.5 flex items-center justify-between text-[11.5px] text-faint">
                      <span>
                        {humanSize(t.done)} / {humanSize(t.total)} · {pct.toFixed(0)}%
                      </span>
                      <button
                        className="text-muted hover:text-[var(--danger)]"
                        onClick={() => onCancel(t.id)}
                      >
                        {tr("tasks.cancel")}
                      </button>
                    </div>
                  </>
                ) : (
                  <div className="text-[11.5px] text-faint">
                    {t.message ?? (isDone ? tr("tasks.done") : "")}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
