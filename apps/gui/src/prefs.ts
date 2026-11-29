//! 本地偏好：主题等纯前端设置存 localStorage，重启后保持。

import { useCallback, useState } from "react";

export function usePersistedState<T>(key: string, initial: T): [T, (value: T) => void] {
  const [value, setValue] = useState<T>(() => {
    try {
      const raw = localStorage.getItem(key);
      return raw === null ? initial : (JSON.parse(raw) as T);
    } catch {
      return initial;
    }
  });

  const update = useCallback(
    (next: T) => {
      setValue(next);
      try {
        localStorage.setItem(key, JSON.stringify(next));
      } catch {
        /* 存储被禁用时仅保留本次会话 */
      }
    },
    [key],
  );

  return [value, update];
}
