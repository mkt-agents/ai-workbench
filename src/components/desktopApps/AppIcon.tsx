import { useEffect, useState } from "react";
import { AppWindow } from "lucide-react";
import { cachedAppIcon, loadAppIcon, warmAppIcon } from "../../lib/appIcons";

export default function AppIcon({ path, icon, size = 18 }: { path?: string | null; icon?: string; size?: number }) {
  const [src, setSrc] = useState<string | null>(() => icon ?? cachedAppIcon(path));
  useEffect(() => {
    let alive = true;
    const cached = icon ?? cachedAppIcon(path);
    setSrc(cached);
    if (icon) warmAppIcon(path, icon);
    else if (path?.toLowerCase().endsWith(".exe") && !cached) {
      void loadAppIcon(path).then(value => { if (alive) setSrc(value); });
    }
    return () => { alive = false; };
  }, [path, icon]);
  return src
    ? <img className="dapps-app-icon" style={{ width: size, height: size }} src={`data:image/png;base64,${src}`} alt="" draggable={false} />
    : <AppWindow className="dapps-app-icon" size={size} aria-hidden="true" />;
}
