import icons from "../../../submission_strategy/jfr/web/static/module-icons.json";
import sprite from "../../../submission_strategy/jfr/web/static/lucide.svg?no-inline";

// The server and desktop use the same workspace names and module destinations.
// Search results can also point at individual records, which don't need an icon.
export default function ModuleIcon({ name, size = 16 }: { name: string; size?: number }) {
  if (!Object.hasOwn(icons, name)) return null;
  return <svg className="module-icon" width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
    <use href={`${sprite}#${icons[name as keyof typeof icons]}`} />
  </svg>;
}
