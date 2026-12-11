// A file the app shows, as a chip: a tap opens it; the arrow beside it
// downloads it (only where this app can).
import { useMemo } from "react";
import { useApp } from "../../app/context";
import { Chip, DownloadIcon } from "../../components/ui";
import { deviceBridge } from "../../web/address";
import { type Download, type Downloads, downloads, saveBlob } from "../../web/download";

/** The downloads this app can do (see `downloads`). */
export function useDownloads(): Downloads {
  const { key } = useApp();
  return useMemo(
    () =>
      downloads(deviceBridge(window), {
        key,
        as: new URLSearchParams(location.search).get("as"),
        fetch: (url, init) => fetch(url, init),
        save: saveBlob,
      }),
    [key],
  );
}

/** Runs a download, telling the person how it went. */
export function runDownload(download: Download, toast: (text: string, error?: boolean) => void): void {
  download().then(
    (said) => {
      if (said) toast(said);
    },
    (err) => toast(err instanceof Error ? err.message : String(err), true),
  );
}

/** The Download button for file `name`. */
export function DownloadButton({ name, onClick, className }: { name: string; onClick: () => void; className?: string }) {
  return (
    <button type="button" className={className ?? "file-dl"} aria-label={`Download ${name}`} title={`Download ${name}`} onClick={onClick}>
      <DownloadIcon />
    </button>
  );
}

/** A file's chip: tap (`onOpen`) opens it; Download beside it when
 *  `onDownload` is given. */
export function FileChip({
  name,
  sub,
  title,
  onOpen,
  onDownload,
}: {
  name: string;
  sub?: string | undefined;
  title?: string | undefined;
  onOpen?: (() => void) | undefined;
  onDownload?: (() => void) | undefined;
}) {
  const chip = onOpen ? (
    <Chip sub={sub} title={title ?? name} onClick={onOpen}>
      {name}
    </Chip>
  ) : (
    <Chip sub={sub} title={title ?? name}>
      {name}
    </Chip>
  );
  if (!onDownload) return chip;
  return (
    <span className="file-chip">
      {chip}
      <DownloadButton name={name} onClick={onDownload} />
    </span>
  );
}
