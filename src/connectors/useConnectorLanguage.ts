// Tells the core the app's language, now and on every change, so that the
// servers can write their questions in it.

import { useEffect } from "react";
import { useI18n } from "../i18n";
import { setConnectorsLanguage } from "./api";

export function useConnectorLanguage(): void {
  const { locale } = useI18n();
  useEffect(() => {
    setConnectorsLanguage(locale).catch(() => undefined);
  }, [locale]);
}
