import { useEffect, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";

let cached: string | null = null;

/** App version from tauri.conf.json, fetched once and shared across views. */
export function useAppVersion(): string {
  const [version, setVersion] = useState(cached ?? "");
  useEffect(() => {
    if (cached) return;
    getVersion()
      .then((v) => {
        cached = v;
        setVersion(v);
      })
      .catch(() => setVersion(""));
  }, []);
  return version;
}
