// Site icons, from the ones Chrome already keeps for its tabs and history. The
// `_favicon/` address of an extension only reads that store: a page Chrome has
// no icon for gives a blank globe, never a request to the site or to Google.
// Nothing here may load an icon in any other way (plan 11.6).

/** As `voult_core::icon` takes them; a test holds both to the Rust constants. */
export const SIDE = 32;
export const MAX_ICON = 5 * 1024;

/** A name that cannot exist (RFC 2606), so its answer is what "none" looks like. */
const NOWHERE = "https://voult.invalid/";

export interface Site {
  origin: string;
  /** Chrome files icons by exact page address, so several are worth a try. */
  pages: string[];
}

async function cached(page: string): Promise<Uint8Array<ArrayBuffer>> {
  const url = new URL(chrome.runtime.getURL("/_favicon/"));
  url.searchParams.set("pageUrl", page);
  url.searchParams.set("size", String(SIDE));
  return new Uint8Array(await (await fetch(url)).arrayBuffer());
}

function same(a: Uint8Array, b: Uint8Array): boolean {
  return a.length === b.length && a.every((byte, i) => byte === b[i]);
}

/**
 * Whether an icon would vanish on Voult's dark ground: see-through around the
 * edges and dark in what is left, like a black logo. `rgba` is four bytes a pixel.
 */
export function needsPlate(rgba: ArrayLike<number>): boolean {
  let covered = 0;
  let light = 0;
  for (let i = 0; i < rgba.length; i += 4) {
    const alpha = rgba[i + 3] / 255;
    covered += alpha;
    light += (alpha * (0.2126 * rgba[i] + 0.7152 * rgba[i + 1] + 0.0722 * rgba[i + 2])) / 255;
  }
  const pixels = rgba.length / 4;
  return covered > 0 && covered < 0.95 * pixels && light / covered < 0.25;
}

/** Drawn again, so what is kept is Chrome's own plain PNG and not the site's file. */
async function redraw(png: Uint8Array<ArrayBuffer>): Promise<string | null> {
  const image = await createImageBitmap(new Blob([png]));
  const canvas = new OffscreenCanvas(SIDE, SIDE);
  const draw = canvas.getContext("2d", { willReadFrequently: true });
  if (!draw) return null;
  draw.drawImage(image, 0, 0, SIDE, SIDE);
  if (needsPlate(draw.getImageData(0, 0, SIDE, SIDE).data)) {
    draw.clearRect(0, 0, SIDE, SIDE);
    draw.fillStyle = "#fff";
    draw.beginPath();
    draw.roundRect(0, 0, SIDE, SIDE, 7);
    draw.fill();
    draw.drawImage(image, 4, 4, SIDE - 8, SIDE - 8);
  }
  image.close();
  const out = new Uint8Array(await (await canvas.convertToBlob({ type: "image/png" })).arrayBuffer());
  return out.length <= MAX_ICON ? btoa(String.fromCharCode(...out)) : null;
}

/** The icons Chrome has for these sites, by origin, as PNG in base64. */
export async function cachedIcons(sites: Site[]): Promise<Record<string, string>> {
  const found: Record<string, string> = {};
  const none = await cached(NOWHERE);
  for (const { origin, pages } of sites) {
    for (const page of pages) {
      const png = await cached(page);
      if (same(png, none)) continue;
      // One icon that cannot be read must not cost the others theirs.
      const icon = await redraw(png).catch(() => null);
      if (icon) found[origin] = icon;
      break;
    }
  }
  return found;
}
