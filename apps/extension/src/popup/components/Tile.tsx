import { hueOf } from "../../lib/display.ts";

/**
 * The site's icon as kept in the vault, or a letter in a muted colour from the
 * title. No network requests: `icon` is the image itself, a PNG in base64.
 */
export function Tile({ title, icon }: { title: string; icon: string | undefined }) {
  if (icon) {
    return (
      <span className="tile" aria-hidden="true">
        <img src={`data:image/png;base64,${icon}`} width={20} height={20} alt="" />
      </span>
    );
  }
  return (
    <span className="tile" style={{ background: `hsl(${hueOf(title)} 30% 28%)` }} aria-hidden="true">
      {(title.trim()[0] ?? "?").toUpperCase()}
    </span>
  );
}
