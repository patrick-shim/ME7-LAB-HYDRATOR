import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Icon, desktop } from "../ui";
import { KeyText } from "./KeyText";
import { t, tx } from "../i18n";
import { gapsUnread, type LabGaps } from "../lab-view";

/** What a page needs that this tenant's lab app was set up without (src-tauri/src/auth.rs LATER_WRITE_SCOPES names the pages). */
export function MissingPermissions({ page, labId, signedIn, onConnect }: {
  page: "dehydrate" | "signals" | "identity"; labId: string; signedIn: boolean; onConnect: () => void;
}) {
  const [found, setFound] = useState<LabGaps>({ labId: "", gaps: [] });
  useEffect(() => {
    if (!desktop || !signedIn) { setFound({ labId: "", gaps: [] }); return; }
    let current = true;
    invoke<string[]>("lab_app_permission_gaps", { labId, page })
      .then(gaps => { if (current) setFound({ labId, gaps }); })
      // A read that could not tell says nothing: the notices that were showing for this lab stay.
      .catch(() => { if (current) setFound(shown => gapsUnread(shown, labId)); });
    return () => { current = false; };
  }, [labId, page, signedIn]);
  if (found.labId !== labId) return null;
  return <>{found.gaps.map(gap => <div key={gap} className="notice turn"><Icon name="key" size={17} /><KeyText as="div">{tx(gap)} <button className="button small ghost" onClick={onConnect}>{t("Open Connect")}</button></KeyText></div>)}</>;
}
