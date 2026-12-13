import { useState, type SyntheticEvent } from "react";
import { useSaveImage, type SaveImageResult } from "../components/useSaveImage";
import { useT } from "../i18n";
import { IconDownload } from "../icons";
import { ProjectButton } from "../projects/ProjectButton";
import "./imageActions.css";

// The requested format can differ from the actual output. Read the loaded
// asset itself, even when the displayed image has been scaled down.
export function useImageDimensions(path: string) {
  const [size, setSize] = useState<{ path: string; label: string } | null>(null);
  const onLoad = ({ currentTarget }: SyntheticEvent<HTMLImageElement>) => {
    const { naturalWidth: width, naturalHeight: height } = currentTarget;
    if (!width || !height) return;
    let a = width;
    let b = height;
    while (b) [a, b] = [b, a % b];
    const ratio = Math.max(width, height) / a < 100 ? ` · ${width / a}:${height / a}` : "";
    setSize({ path, label: `${width} × ${height} px${ratio}` });
  };
  return { onLoad, label: size?.path === path ? size.label : null };
}

export function ImageActions({ path, onImageSaved }: {
  path: string;
  onImageSaved: (result: SaveImageResult) => void;
}) {
  const t = useT();
  const { busy, save } = useSaveImage(path, onImageSaved);
  return (
    <div className="image-actions">
      <button type="button" className="btn btn-secondary btn-sm" disabled={busy} onClick={() => void save()}>
        <IconDownload size={15} />
        {t.imageEdit.download}
      </button>
      <ProjectButton kind="image" path={path} iconOnly />
    </div>
  );
}
