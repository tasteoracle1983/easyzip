import { baseName } from "../api";
import { t } from "../i18n";
import { Button, Card, Icon } from "../ui";

export default function Home({
  recent,
  onOpen,
  onPickArchive,
  onNewCompress,
}: {
  recent: string[];
  onOpen: (path: string) => void;
  onPickArchive: () => void;
  onNewCompress: () => void;
}) {
  return (
    <div className="mx-auto w-full max-w-3xl">
      <div className="mb-8">
        <h1 className="text-[27px] font-medium tracking-tight">{t("app.name")}</h1>
        <p className="mt-1 text-[13px] text-muted">{t("app.tagline")}</p>
      </div>

      <div
        className="mb-6 flex flex-col items-center justify-center rounded-xl border-2 border-dashed border-line bg-surface px-6 py-14 text-center transition-colors duration-200 hover:border-brand/50"
      >
        <div className="mb-4 flex h-14 w-14 items-center justify-center rounded-xl bg-[var(--brand-soft)] text-brand">
          <Icon name="archive" size={24} />
        </div>
        <p className="text-[15px]">{t("home.drop")}</p>
        <p className="mt-1 text-[12.5px] text-muted">{t("home.dropHint")}</p>
        <div className="mt-5 flex gap-2">
          <Button variant="primary" onClick={onNewCompress}>
            <Icon name="plus" size={16} />
            {t("home.newArchive")}
          </Button>
          <Button onClick={onPickArchive}>
            <Icon name="folder" size={16} />
            {t("home.openArchive")}
          </Button>
        </div>
      </div>

      <div className="mb-3 flex items-center justify-between">
        <h2 className="text-[13px] font-medium text-muted">{t("home.recent")}</h2>
        <span className="text-[12px] text-faint">{t("home.items", { n: recent.length })}</span>
      </div>

      <Card>
        {recent.length === 0 ? (
          <div className="px-4 py-8 text-center text-[12.5px] text-faint">{t("home.empty")}</div>
        ) : (
          <ul>
            {recent.map((p) => (
              <li key={p}>
                <button
                  onClick={() => onOpen(p)}
                  className="flex w-full items-center gap-3 rounded-lg px-3 py-2.5 text-left transition-colors duration-200 hover:bg-[var(--surface-2)]"
                >
                  <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-[var(--surface-2)] text-muted">
                    <Icon name="archive" size={17} />
                  </span>
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-[13px]">{baseName(p)}</span>
                    <span className="block truncate text-[11.5px] text-faint">{p}</span>
                  </span>
                  <span className="text-[12px] text-faint">{t("home.open")}</span>
                </button>
              </li>
            ))}
          </ul>
        )}
      </Card>

      <p className="mt-6 text-center text-[11.5px] text-faint">{t("home.footer")}</p>
    </div>
  );
}
