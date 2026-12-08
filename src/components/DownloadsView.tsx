import { api, type Job, type JobState } from "../lib/api";
import { run, useStore } from "../lib/store";
import { Icon } from "./Icon";

const LABELS: Record<JobState, string> = {
  queued: "Waiting",
  fetching: "Getting details",
  downloading: "Downloading",
  converting: "Converting to MP3",
  finalizing: "Adding to library",
  ready: "Added to library",
  failed: "Failed",
  cancelled: "Cancelled",
};

const FINISHED = new Set<JobState>(["ready", "failed", "cancelled"]);

function DownloadRow({ job }: { job: Job }) {
  const percent = useStore((s) => s.progress[job.id] ?? 0);
  const title = job.title ?? `youtube.com/watch?v=${job.youtubeId}`;
  const downloading = job.state === "downloading";
  return (
    <li className="download">
      <div className="download-text">
        <div className="track-title" title={title}>
          {title}
        </div>
        <div className={job.state === "failed" ? "download-state failed" : "download-state"}>
          {LABELS[job.state]}
          {downloading && ` ${Math.round(percent)}%`}
          {job.error && `: ${job.error}`}
        </div>
        {downloading && (
          <progress max={100} value={percent} aria-label={`Download progress for ${title}`} />
        )}
      </div>
      {(job.state === "failed" || job.state === "cancelled") && (
        <button type="button" onClick={() => void run(() => api.retryDownload(job.id))}>
          Retry
        </button>
      )}
      {!FINISHED.has(job.state) && job.state !== "finalizing" && (
        <button type="button" onClick={() => void run(() => api.cancelDownload(job.id))}>
          Cancel
        </button>
      )}
    </li>
  );
}

export function DownloadsView() {
  const jobs = useStore((s) => s.jobs);
  return (
    <section className="page" aria-label="Downloads">
      <header className="page-header">
        <div>
          <h1>Downloads</h1>
          <p className="hint">Only download music you own or have permission to download.</p>
        </div>
        <div className="page-actions">
          <button
            type="button"
            disabled={!jobs.some((job) => FINISHED.has(job.state))}
            onClick={() => void run(api.clearFinishedDownloads)}
          >
            Clear finished
          </button>
        </div>
      </header>
      {jobs.length > 0 ? (
        <ul className="downloads">
          {jobs.map((job) => (
            <DownloadRow key={job.id} job={job} />
          ))}
        </ul>
      ) : (
        <div className="empty">
          <Icon name="download" />
          <h2>No downloads</h2>
          <p>Paste a YouTube link above to save it as an MP3.</p>
        </div>
      )}
    </section>
  );
}
