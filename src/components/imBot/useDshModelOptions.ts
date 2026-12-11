import { useCallback, useEffect, useRef, useState } from "react";
import type { DshModelCapabilities, DshModelCatalog } from "../../core/types";
import { imApi } from "../../lib/im/api";
import { selectedDshModel } from "../../lib/im/engineModels";

/** Probes are configuration-only, isolated from every live account/session. */
export function useDshModelOptions(enabled: boolean, profileId: string, workspacePath: string, requestedModel: string) {
  const [catalog, setCatalog] = useState<DshModelCatalog | null>(null);
  const [catalogBusy, setCatalogBusy] = useState(false);
  const [catalogError, setCatalogError] = useState("");
  const [capabilities, setCapabilities] = useState<DshModelCapabilities | null>(null);
  const [capabilityBusy, setCapabilityBusy] = useState(false);
  const [capabilityError, setCapabilityError] = useState("");
  const [version, setVersion] = useState(0);
  const refresh = useRef(false);
  const generation = useRef(0);
  const capabilityCache = useRef(new Map<string, DshModelCapabilities>());
  const root = workspacePath.trim();
  const rootReady = /^(?:[a-z]:[\\/]|\\\\[^\\]+\\[^\\]+)/i.test(root);
  const reload = useCallback((force = true) => { refresh.current = force; if(force)capabilityCache.current.clear(); setVersion(current => current + 1); }, []);
  useEffect(() => {
    const request = ++generation.current;
    setCatalog(null); setCapabilities(null); setCatalogError(""); setCapabilityError("");
    if (!enabled || !rootReady) { setCatalogBusy(false); return; }
    setCatalogBusy(true);
    const force = refresh.current; refresh.current = false;
    const timer=window.setTimeout(()=>{void imApi.dshModels(profileId, force, root).then(result => {
      if (request === generation.current) setCatalog(result);
    }, error => { if (request === generation.current) setCatalogError(String(error)); }).finally(() => {
      if (request === generation.current) setCatalogBusy(false);
    });},200);
    return () => { generation.current += 1; window.clearTimeout(timer); };
  }, [enabled, profileId, root, rootReady, version]);
  const model = selectedDshModel(catalog, requestedModel);
  useEffect(() => {
    let cancelled = false;
    setCapabilities(null); setCapabilityError(""); setCapabilityBusy(false);
    if (!enabled || !rootReady || !catalog || !model || !catalog.groups.some(group => group.options.some(option => option.value === model))) return;
    const key=JSON.stringify([profileId,root,model]);
    const cached=capabilityCache.current.get(key);
    if(cached && Date.now()-Date.parse(cached.checkedAt)<120_000){setCapabilities(cached);return;}
    setCapabilityBusy(true);
    const timer=window.setTimeout(()=>{void imApi.dshCapabilities(profileId, model, root).then(result => { if (!cancelled) {setCapabilities(result);capabilityCache.current.set(key,result);} }, error => { if (!cancelled) setCapabilityError(String(error)); }).finally(() => { if (!cancelled) setCapabilityBusy(false); });},200);
    return () => { cancelled = true; window.clearTimeout(timer); };
  }, [enabled, profileId, root, rootReady, catalog, model]);
  return { catalog, catalogBusy, catalogError, capabilities, capabilityBusy, capabilityError, model, rootReady, reload };
}
