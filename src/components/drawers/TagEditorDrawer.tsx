import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Drawer } from "vaul";
import { Disc3, ImagePlus, Save, Trash2, X } from "lucide-react";
import { toast } from "sonner";
import { api, coverUrl } from "@/lib/tauri";
import { useLibraryStore } from "@/stores/useLibraryStore";
import { useUiStore } from "@/stores/useUiStore";
import { Button } from "@/components/ui/button";

export function TagEditorDrawer() {
  const track = useUiStore((s) => s.tagEditorTrack);
  const openTagEditor = useUiStore((s) => s.openTagEditor);
  const refreshAll = useLibraryStore((s) => s.refreshAll);

  const [title, setTitle] = useState("");
  const [artist, setArtist] = useState("");
  const [albumArtist, setAlbumArtist] = useState("");
  const [album, setAlbum] = useState("");
  const [composer, setComposer] = useState("");
  const [year, setYear] = useState("");
  const [genre, setGenre] = useState("");
  const [trackNo, setTrackNo] = useState("");
  const [discNo, setDiscNo] = useState("");
  const [lyrics, setLyrics] = useState("");
  const [lyricsDirty, setLyricsDirty] = useState(false);
  const [loadingLyrics, setLoadingLyrics] = useState(false);
  const [newCoverPath, setNewCoverPath] = useState<string | null>(null);
  const [newCoverPreviewPath, setNewCoverPreviewPath] = useState<string | null>(null);
  const [removeCover, setRemoveCover] = useState(false);
  const [saving, setSaving] = useState(false);

  const isVirtual =
    Boolean(track?.cueStartFrame !== null && track?.cueStartFrame !== undefined) ||
    Boolean(track?.isoTrackIndex !== null && track?.isoTrackIndex !== undefined);

  useEffect(() => {
    if (!track) return;
    setTitle(track.title);
    setArtist(track.artist);
    setAlbumArtist(track.albumArtist);
    setAlbum(track.album);
    setComposer(track.composer ?? "");
    setYear(track.year ? String(track.year) : "");
    setGenre(track.genre ?? "");
    setTrackNo(track.trackNumber ? String(track.trackNumber) : "");
    setDiscNo(track.discNumber ? String(track.discNumber) : "");
    setLyrics("");
    setLyricsDirty(false);
    setNewCoverPath(null);
    setNewCoverPreviewPath(null);
    setRemoveCover(false);

    if (
      track.cueStartFrame !== null &&
      track.cueStartFrame !== undefined
    ) {
      return;
    }
    if (track.isoTrackIndex !== null && track.isoTrackIndex !== undefined) {
      return;
    }
    if (track.id <= 0) return;

    let cancelled = false;
    setLoadingLyrics(true);
    void api
      .getEmbeddedLyrics(track.id)
      .then((res) => {
        if (!cancelled && res) {
          setLyrics(res);
        }
      })
      .catch(() => {})
      .finally(() => {
        if (!cancelled) setLoadingLyrics(false);
      });
    return () => {
      cancelled = true;
    };
  }, [track]);

  const handlePickCover = async () => {
    const selected = await open({
      filters: [{ name: "Cover Image", extensions: ["jpg", "jpeg", "png", "webp"] }],
      multiple: false,
    });
    if (typeof selected === "string") {
      try {
        const staged = await api.stageCoverPreview(selected);
        setNewCoverPath(selected);
        setNewCoverPreviewPath(staged);
        setRemoveCover(false);
      } catch (e) {
        toast.error(String(e));
      }
    }
  };

  const handleSave = async () => {
    if (!track || isVirtual) return;
    const parsePositiveInt = (
      raw: string,
      label: string,
      min: number,
      max: number,
    ): { ok: true; value: number | null } | { ok: false } => {
      const trimmed = raw.trim();
      if (!trimmed) return { ok: true, value: null };
      if (!/^\d+$/.test(trimmed)) {
        toast.error(`${label} must be a whole number`);
        return { ok: false };
      }
      const n = Number(trimmed);
      if (!Number.isInteger(n) || n < min || n > max) {
        toast.error(`${label} must be between ${min} and ${max}`);
        return { ok: false };
      }
      return { ok: true, value: n };
    };

    const parsedYear = parsePositiveInt(year, "Year", 1000, 2999);
    if (!parsedYear.ok) return;
    const parsedTrackNo = parsePositiveInt(trackNo, "Track #", 1, 9999);
    if (!parsedTrackNo.ok) return;
    const parsedDiscNo = parsePositiveInt(discNo, "Disc #", 1, 9999);
    if (!parsedDiscNo.ok) return;

    setSaving(true);
    try {
      const updated = await api.editTrackTags(track.id, {
        title: title.trim() || track.title,
        artist: artist.trim() || track.artist,
        albumArtist: albumArtist.trim() || track.albumArtist,
        album: album.trim() || track.album,
        composer: composer.trim() || null,
        year: parsedYear.value,
        genre: genre.trim() || null,
        trackNumber: parsedTrackNo.value,
        discNumber: parsedDiscNo.value,
        embeddedLyrics: lyricsDirty ? lyrics : null,
        coverImagePath: newCoverPath,
        removeCover,
      });
      const identityChanged =
        updated.album !== track.album ||
        updated.albumArtist !== track.albumArtist ||
        updated.artist !== track.artist ||
        updated.coverPath !== track.coverPath ||
        updated.year !== track.year;
      if (identityChanged) {
        await refreshAll();
      } else {
        useLibraryStore.getState().patchTrack(updated);
      }
      toast.success("Tags saved to file & library");
      openTagEditor(null);
    } catch (e) {
      toast.error(String(e));
    } finally {
      setSaving(false);
    }
  };

  const previewUrl = removeCover
    ? null
    : newCoverPreviewPath
      ? coverUrl(newCoverPreviewPath)
      : coverUrl(track?.coverPath ?? null);

  return (
    <Drawer.Root
      open={track !== null}
      onOpenChange={(next) => {
        if (!next) openTagEditor(null);
      }}
    >
      <Drawer.Portal>
        <Drawer.Overlay className="fixed inset-0 z-[55] bg-black/60 backdrop-blur-[2px]" />
        <Drawer.Content className="fixed inset-x-0 bottom-0 z-[60] mx-auto max-w-[760px] rounded-t-2xl border border-b-0 border-white/[0.1] bg-[#111317] text-[#F3F4F6] shadow-2xl outline-none">
          <div className="mx-auto mt-3 h-1 w-10 rounded-full bg-white/[0.18]" />

          <div className="flex items-center justify-between px-6 pt-4 pb-3">
            <div>
              <Drawer.Title className="text-[15px] font-semibold">
                Tag & Cover Art Editor
              </Drawer.Title>
              <p className="truncate text-[11px] text-[#5B6069] max-w-[600px]">
                {track?.path}
              </p>
            </div>
            <Button
              variant="ghost"
              size="icon-sm"
              onClick={() => openTagEditor(null)}
            >
              <X className="h-4 w-4" strokeWidth={1.5} />
            </Button>
          </div>

          <div className="max-h-[68vh] overflow-y-auto px-6 pb-7 space-y-4">
            {isVirtual && (
              <div className="rounded-xl border border-[#FBBF24]/30 bg-[#FBBF24]/10 px-4 py-2.5 text-xs text-[#FBBF24]">
                Virtual tracks from `.cue` sheets or SACD `.iso` images are read-only.
              </div>
            )}

            <div className="flex flex-col sm:flex-row gap-5">
              {/* Cover Art Preview */}
              <div className="flex flex-col items-center gap-2 shrink-0">
                <div className="h-28 w-28 overflow-hidden rounded-xl border border-white/[0.1] bg-[#0A0B0D]">
                  {previewUrl ? (
                    <img
                      src={previewUrl}
                      alt=""
                      className="h-full w-full object-cover"
                    />
                  ) : (
                    <div className="flex h-full w-full items-center justify-center text-[#3A3E47]">
                      <Disc3 className="h-9 w-9" strokeWidth={1.25} />
                    </div>
                  )}
                </div>
                <div className="flex items-center gap-1.5">
                  <Button
                    variant="secondary"
                    size="sm"
                    disabled={isVirtual}
                    onClick={() => void handlePickCover()}
                  >
                    <ImagePlus className="h-3 w-3" strokeWidth={1.5} />
                    <span>Art</span>
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    disabled={isVirtual}
                    onClick={() => {
                      setNewCoverPath(null);
                      setRemoveCover(true);
                    }}
                    title="Remove Cover Art"
                  >
                    <Trash2 className="h-3.5 w-3.5 text-[#F87171]" strokeWidth={1.5} />
                  </Button>
                </div>
              </div>

              {/* Metadata Fields */}
              <div className="grid flex-1 grid-cols-1 sm:grid-cols-2 gap-3">
                <Field label="Title" value={title} onChange={setTitle} disabled={isVirtual} />
                <Field label="Artist" value={artist} onChange={setArtist} disabled={isVirtual} />
                <Field label="Album" value={album} onChange={setAlbum} disabled={isVirtual} />
                <Field
                  label="Album Artist"
                  value={albumArtist}
                  onChange={setAlbumArtist}
                  disabled={isVirtual}
                />
                <Field
                  label="Composer"
                  value={composer}
                  onChange={setComposer}
                  disabled={isVirtual}
                />
                <Field label="Genre" value={genre} onChange={setGenre} disabled={isVirtual} />
                <div className="grid grid-cols-3 gap-2 sm:col-span-2">
                  <Field label="Year" value={year} onChange={setYear} disabled={isVirtual} />
                  <Field label="Track #" value={trackNo} onChange={setTrackNo} disabled={isVirtual} />
                  <Field label="Disc #" value={discNo} onChange={setDiscNo} disabled={isVirtual} />
                </div>
              </div>
            </div>

            <div className="space-y-1">
              <label className="text-[11px] text-[#8A8F98]">
                {loadingLyrics
                  ? "Embedded Lyrics (loading...)"
                  : lyricsDirty
                    ? "Embedded Lyrics (modified — clear to remove tag)"
                    : "Embedded Lyrics"}
              </label>
              <textarea
                value={lyrics}
                onChange={(e) => {
                  setLyrics(e.target.value);
                  setLyricsDirty(true);
                }}
                disabled={isVirtual}
                rows={4}
                placeholder="Paste plain or synced LRC lyrics to embed directly inside the audio file..."
                className="w-full rounded-lg border border-white/[0.08] bg-[#0A0B0D] px-3 py-2 text-xs text-[#F3F4F6] placeholder:text-[#5B6069] focus:border-[#818CF8] focus:outline-none disabled:opacity-50"
              />
            </div>

            <div className="flex justify-end gap-2 pt-1">
              <Button variant="ghost" size="sm" onClick={() => openTagEditor(null)}>
                Cancel
              </Button>
              <Button
                variant="default"
                size="sm"
                disabled={isVirtual || saving}
                onClick={() => void handleSave()}
              >
                <Save className="h-3.5 w-3.5" strokeWidth={1.5} />
                <span>{saving ? "Saving..." : "Save Tags"}</span>
              </Button>
            </div>
          </div>
        </Drawer.Content>
      </Drawer.Portal>
    </Drawer.Root>
  );
}

function Field({
  label,
  value,
  onChange,
  disabled,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  disabled: boolean;
}) {
  return (
    <div className="space-y-1">
      <label className="text-[11px] text-[#8A8F98]">{label}</label>
      <input
        value={value}
        onChange={(e) => onChange(e.target.value)}
        disabled={disabled}
        className="h-8 w-full rounded-lg border border-white/[0.08] bg-[#0A0B0D] px-2.5 text-xs text-[#F3F4F6] focus:border-[#818CF8] focus:outline-none disabled:opacity-50"
      />
    </div>
  );
}

/** Batch editor applying shared album metadata and cover art to all non-virtual tracks in an album. */
export function AlbumTagEditorDrawer() {
  const target = useUiStore((s) => s.albumTagEditor);
  const openAlbumTagEditor = useUiStore((s) => s.openAlbumTagEditor);
  const selectAlbum = useUiStore((s) => s.selectAlbum);
  const refreshAll = useLibraryStore((s) => s.refreshAll);

  const [album, setAlbum] = useState("");
  const [albumArtist, setAlbumArtist] = useState("");
  const [composer, setComposer] = useState("");
  const [composerDirty, setComposerDirty] = useState(false);
  const [year, setYear] = useState("");
  const [genre, setGenre] = useState("");
  const [genreDirty, setGenreDirty] = useState(false);
  const [newCoverPath, setNewCoverPath] = useState<string | null>(null);
  const [newCoverPreviewPath, setNewCoverPreviewPath] = useState<string | null>(null);
  const [removeCover, setRemoveCover] = useState(false);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!target) return;
    const first = target.tracks[0];
    const shared = (
      getter: (t: NonNullable<typeof target>["tracks"][number]) => string | null | undefined,
    ) => {
      const values = new Set(target.tracks.map((t) => (getter(t) ?? "").trim()));
      return values.size === 1 ? (Array.from(values)[0] ?? "") : "";
    };
    setAlbum(target.album);
    setAlbumArtist(target.albumArtist);
    setComposer(shared((t) => t.composer));
    setComposerDirty(false);
    const years = new Set(target.tracks.map((t) => (t.year ? String(t.year) : "")));
    setYear(years.size === 1 ? (Array.from(years)[0] ?? "") : (first?.year ? String(first.year) : ""));
    setGenre(shared((t) => t.genre));
    setGenreDirty(false);
    setNewCoverPath(null);
    setNewCoverPreviewPath(null);
    setRemoveCover(false);
  }, [target]);

  const editableTracks = (target?.tracks ?? []).filter(
    (t) =>
      (t.cueStartFrame === null || t.cueStartFrame === undefined) &&
      (t.isoTrackIndex === null || t.isoTrackIndex === undefined) &&
      t.id > 0,
  );
  const skippedCount = (target?.tracks.length ?? 0) - editableTracks.length;
  const allVirtual = Boolean(target && editableTracks.length === 0);

  const handlePickCover = async () => {
    const selected = await open({
      filters: [{ name: "Cover Image", extensions: ["jpg", "jpeg", "png", "webp"] }],
      multiple: false,
    });
    if (typeof selected === "string") {
      try {
        const staged = await api.stageCoverPreview(selected);
        setNewCoverPath(selected);
        setNewCoverPreviewPath(staged);
        setRemoveCover(false);
      } catch (e) {
        toast.error(String(e));
      }
    }
  };

  const handleSave = async () => {
    if (!target || allVirtual) return;
    const nextAlbum = album.trim();
    const nextAA = albumArtist.trim();
    const trimmedYear = year.trim();
    let parsedYear: number | null = null;
    if (trimmedYear) {
      if (!/^\d+$/.test(trimmedYear)) {
        toast.error("Please enter a valid 4-digit year");
        return;
      }
      parsedYear = Number(trimmedYear);
      if (!Number.isInteger(parsedYear) || parsedYear < 1000 || parsedYear > 2999) {
        toast.error("Please enter a valid 4-digit year");
        return;
      }
    }

    setSaving(true);
    try {
      const res = await api.editAlbumTags(
        editableTracks.map((t) => t.id),
        {
          album: nextAlbum || null,
          albumArtist: nextAA || null,
          composer: composerDirty ? composer : null,
          year: parsedYear,
          genre: genreDirty ? genre : null,
          coverImagePath: newCoverPath,
          removeCover,
        },
      );
      await refreshAll();
      if (
        (nextAlbum && nextAlbum !== target.album) ||
        (nextAA && nextAA !== target.albumArtist)
      ) {
        selectAlbum({
          album: nextAlbum || target.album,
          albumArtist: nextAA || target.albumArtist,
        });
      }
      toast.success(
        `Updated ${res.updated} track${res.updated === 1 ? "" : "s"}${res.skippedVirtual > 0 ? ` (${res.skippedVirtual} virtual skipped)` : ""}${res.failed > 0 ? ` · ${res.failed} failed` : ""}`,
      );
      openAlbumTagEditor(null);
    } catch (e) {
      toast.error(String(e));
    } finally {
      setSaving(false);
    }
  };

  const previewUrl = removeCover
    ? null
    : newCoverPreviewPath
      ? coverUrl(newCoverPreviewPath)
      : coverUrl(target?.coverPath ?? null);

  return (
    <Drawer.Root
      open={target !== null}
      onOpenChange={(next) => {
        if (!next) openAlbumTagEditor(null);
      }}
    >
      <Drawer.Portal>
        <Drawer.Overlay className="fixed inset-0 z-[55] bg-black/60 backdrop-blur-[2px]" />
        <Drawer.Content className="fixed inset-x-0 bottom-0 z-[60] mx-auto max-w-[720px] rounded-t-2xl border border-b-0 border-white/[0.1] bg-[#111317] text-[#F3F4F6] shadow-2xl outline-none">
          <div className="mx-auto mt-3 h-1 w-10 rounded-full bg-white/[0.18]" />

          <div className="flex items-center justify-between px-6 pt-4 pb-3">
            <div>
              <Drawer.Title className="text-[15px] font-semibold">
                Edit Album Tags
              </Drawer.Title>
              <p className="truncate text-[11px] text-[#8A8F98] max-w-[560px]">
                Applies shared fields to {editableTracks.length}{" "}
                {editableTracks.length === 1 ? "track" : "tracks"}
                {skippedCount > 0 ? ` (${skippedCount} virtual read-only skipped)` : ""}
              </p>
            </div>
            <Button
              variant="ghost"
              size="icon-sm"
              onClick={() => openAlbumTagEditor(null)}
            >
              <X className="h-4 w-4" strokeWidth={1.5} />
            </Button>
          </div>

          <div className="max-h-[68vh] overflow-y-auto px-6 pb-7 space-y-4">
            {allVirtual && (
              <div className="rounded-xl border border-[#FBBF24]/30 bg-[#FBBF24]/10 px-4 py-2.5 text-xs text-[#FBBF24]">
                All tracks in this album are virtual (`.cue` or SACD `.iso`) and read-only.
              </div>
            )}

            <div className="flex flex-col sm:flex-row gap-5">
              <div className="flex flex-col items-center gap-2 shrink-0">
                <div className="h-28 w-28 overflow-hidden rounded-xl border border-white/[0.1] bg-[#0A0B0D]">
                  {previewUrl ? (
                    <img
                      src={previewUrl}
                      alt=""
                      className="h-full w-full object-cover"
                    />
                  ) : (
                    <div className="flex h-full w-full items-center justify-center text-[#3A3E47]">
                      <Disc3 className="h-9 w-9" strokeWidth={1.25} />
                    </div>
                  )}
                </div>
                <div className="flex items-center gap-1.5">
                  <Button
                    variant="secondary"
                    size="sm"
                    disabled={allVirtual}
                    onClick={() => void handlePickCover()}
                  >
                    <ImagePlus className="h-3 w-3" strokeWidth={1.5} />
                    <span>Art</span>
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    disabled={allVirtual}
                    onClick={() => {
                      setNewCoverPath(null);
                      setRemoveCover(true);
                    }}
                    title="Remove Cover Art"
                  >
                    <Trash2 className="h-3.5 w-3.5 text-[#F87171]" strokeWidth={1.5} />
                  </Button>
                </div>
              </div>

              <div className="grid flex-1 grid-cols-1 sm:grid-cols-2 gap-3">
                <Field label="Album" value={album} onChange={setAlbum} disabled={allVirtual} />
                <Field
                  label="Album Artist"
                  value={albumArtist}
                  onChange={setAlbumArtist}
                  disabled={allVirtual}
                />
                <Field
                  label="Composer (edit to overwrite)"
                  value={composer}
                  onChange={(v) => {
                    setComposer(v);
                    setComposerDirty(true);
                  }}
                  disabled={allVirtual}
                />
                <Field
                  label="Genre (edit to overwrite)"
                  value={genre}
                  onChange={(v) => {
                    setGenre(v);
                    setGenreDirty(true);
                  }}
                  disabled={allVirtual}
                />
                <Field label="Year" value={year} onChange={setYear} disabled={allVirtual} />
              </div>
            </div>

            <div className="flex justify-end gap-2 pt-1">
              <Button variant="ghost" size="sm" onClick={() => openAlbumTagEditor(null)}>
                Cancel
              </Button>
              <Button
                variant="default"
                size="sm"
                disabled={allVirtual || saving}
                onClick={() => void handleSave()}
              >
                <Save className="h-3.5 w-3.5" strokeWidth={1.5} />
                <span>{saving ? "Saving..." : "Apply to Album"}</span>
              </Button>
            </div>
          </div>
        </Drawer.Content>
      </Drawer.Portal>
    </Drawer.Root>
  );
}
