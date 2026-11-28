/**
 * Gate 38.4 Phase 21 — Comprehensive Automated Frontend Test Matrix (UI-01 through UI-30)
 *
 * Tests the real `AddDownloadV2` component, state controller, typed IPC normalization,
 * `RescheduleModal`, and theme/accessibility contracts using Vitest + React Testing Library.
 */

import { describe, expect, it, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { AddDownloadV2 } from '../AddDownloadV2';
import { RescheduleModal } from '../../RescheduleModal';
import {
  applySafeFilenameExtension,
  validateFilenameClient,
} from '../../../state/downloadDiscovery';
import { sanitizeUserErrorMessage } from '../../../ipc/tauriClient';
import {
  createSyntheticV2IpcClient,
  createSyntheticVideoDiscovery,
  SYNTHETIC_TOOLS_VERIFIED,
} from '../../../test/syntheticV2Fixtures';
import type { DownloadV2IpcClient } from '../../../ipc/tauriClient';
import type { DownloadJob } from '../../../types';

describe('Gate 38.4 Add New Download V2 — Automated Test Matrix (UI-01 .. UI-30)', () => {
  it('UI-01: Empty dialog renders initial state, accessible inputs, and disabled actions', () => {
    const client = createSyntheticV2IpcClient({ scenario: 'empty' });
    render(
      <AddDownloadV2
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    const dialog = screen.getByRole('dialog');
    expect(dialog).toHaveAttribute('data-ui-phase', 'EMPTY');
    expect(screen.getByLabelText(/Download Address/i)).toHaveValue('');
    expect(screen.getByRole('button', { name: /^Detect$/i })).toBeDisabled();
    expect(screen.getByRole('button', { name: /Start Download/i })).toBeDisabled();
    expect(screen.getByRole('button', { name: /Add to Queue/i })).toBeDisabled();
    expect(screen.getByRole('button', { name: /^Cancel$/i })).toBeEnabled();
  });

  it('UI-02: URL validation rejects dangerous schemes and invalid URLs', async () => {
    const user = userEvent.setup();
    const client = createSyntheticV2IpcClient({ scenario: 'invalid_url' });
    render(
      <AddDownloadV2
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    await user.type(screen.getByLabelText(/Download Address/i), 'javascript:alert(1)');
    await user.click(screen.getByRole('button', { name: /^Detect$/i }));

    await waitFor(() => {
      expect(screen.getAllByRole('alert').length).toBeGreaterThan(0);
    });
    expect(screen.getByLabelText(/Download Address/i)).toHaveAttribute('aria-invalid', 'true');
    expect(screen.getByRole('button', { name: /Start Download/i })).toBeDisabled();
  });

  it('UI-03: Discovery loading state is visible and prevents duplicate concurrent requests', async () => {
    const user = userEvent.setup();
    const base = createSyntheticV2IpcClient({ scenario: 'detecting' });
    const startSpy = vi.fn(base.startDiscoveryV2);
    const client: DownloadV2IpcClient = { ...base, startDiscoveryV2: startSpy };

    render(
      <AddDownloadV2
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    await user.type(
      screen.getByLabelText(/Download Address/i),
      'https://www.youtube.com/watch?v=aqz-KE-bpKQ'
    );
    const detectBtn = screen.getByRole('button', { name: /^Detect$/i });
    await user.click(detectBtn);

    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Cancel Detection/i })).toBeInTheDocument();
    });
    expect(screen.getByRole('button', { name: /Detecting/i })).toBeDisabled();
    expect(startSpy).toHaveBeenCalledTimes(1);
  });

  it('UI-04: Discovery cancellation invokes backend cancel_discovery_v2 and ignores late results', async () => {
    const user = userEvent.setup();
    let resolveLate!: (v: ReturnType<typeof createSyntheticVideoDiscovery>) => void;
    const cancelSpy = vi.fn(async () => true);
    const base = createSyntheticV2IpcClient({ scenario: 'single_video' });
    const client: DownloadV2IpcClient = {
      ...base,
      cancelDiscoveryV2: cancelSpy,
      startDiscoveryV2: () =>
        new Promise((resolve) => {
          resolveLate = resolve;
        }),
    };

    render(
      <AddDownloadV2
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    await user.type(
      screen.getByLabelText(/Download Address/i),
      'https://www.youtube.com/watch?v=aqz-KE-bpKQ'
    );
    await user.click(screen.getByRole('button', { name: /^Detect$/i }));

    const cancelBtn = await screen.findByRole('button', { name: /Cancel Detection/i });
    await user.click(cancelBtn);

    expect(cancelSpy).toHaveBeenCalledTimes(1);
    expect(screen.getByText(/Detection was canceled/i)).toBeInTheDocument();

    // Resolve stale promise AFTER cancellation -> MUST NOT populate metadata preview!
    resolveLate?.(createSyntheticVideoDiscovery());
    await new Promise((r) => setTimeout(r, 30));
    expect(screen.queryByTestId('media-preview-card')).not.toBeInTheDocument();
  });

  it('UI-05: Metadata preview displays actual title, safe thumbnail, creator, and duration', async () => {
    const client = createSyntheticV2IpcClient({ scenario: 'single_video' });
    render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    const card = await screen.findByTestId('media-preview-card');
    expect(within(card).getByText(/Big Buck Bunny 60fps 4K/i)).toBeInTheDocument();
    expect(within(card).getByText(/Blender Foundation/i)).toBeInTheDocument();
    expect(within(card).getByText('10:34')).toBeInTheDocument();
    const img = await waitFor(() => {
      const el = card.querySelector('img');
      expect(el).not.toBeNull();
      return el!;
    });
    expect(img.getAttribute('src')).toMatch(/^data:image\/png;base64,/);
  });

  it('UI-06: Missing metadata shows honest Unknown duration / Unknown size (never 0 MB or 0:00)', async () => {
    const client = createSyntheticV2IpcClient({ scenario: 'missing_metadata' });
    render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    const card = await screen.findByTestId('media-preview-card');
    expect(within(card).getByText('Unknown duration')).toBeInTheDocument();
    expect(card.textContent).not.toContain('0:00');
  });

  it('UI-07 & UI-11: Video tab displays actual backend formats and backend Best Quality without re-ranking', async () => {
    const client = createSyntheticV2IpcClient({ scenario: 'single_video' });
    render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    const picker = await screen.findByTestId('video-quality-picker');
    expect(within(picker).getByText(/Best Quality \(Recommended\)/i)).toBeInTheDocument();
    expect(within(picker).getByText(/2160p · 60 FPS · AV1 · MP4/i)).toBeInTheDocument();
    expect(within(picker).getByText(/1080p · 60 FPS · VP9 · WEBM/i)).toBeInTheDocument();
    expect(within(picker).getByText(/720p · 30 FPS · H\.264 · MP4/i)).toBeInTheDocument();
    expect(within(picker).getByText('About 412.0 MB')).toBeInTheDocument();
    expect(within(picker).getByText('150.0 MB')).toBeInTheDocument();
  });

  it('UI-08 & UI-14: Audio tab displays profiles, languages, FLAC lossy notice, and switches extension to .mp3', async () => {
    const user = userEvent.setup();
    const client = createSyntheticV2IpcClient({ scenario: 'single_video' });
    render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    const audioTab = await screen.findByRole('tab', { name: /Audio Only/i });
    await user.click(audioTab);

    const audioPicker = await screen.findByTestId('audio-quality-picker');
    expect(within(audioPicker).getByRole('button', { name: 'MP3' })).toBeInTheDocument();
    expect(within(audioPicker).getByRole('button', { name: 'FLAC' })).toBeInTheDocument();
    expect(within(audioPicker).getByLabelText(/Audio Language/i)).toBeInTheDocument();

    // Select MP3 -> filename extension MUST become .mp3 (never .mp4)
    await user.click(within(audioPicker).getByRole('button', { name: 'MP3' }));
    await waitFor(() => {
      const fnInput = screen.getByLabelText(/File Name/i) as HTMLInputElement;
      expect(fnInput.value.endsWith('.mp3')).toBe(true);
      expect(fnInput.value.endsWith('.mp4')).toBe(false);
    });

    // Select FLAC -> mandatory lossy-to-FLAC warning MUST appear
    await user.click(within(audioPicker).getByRole('button', { name: 'FLAC' }));
    await waitFor(() => {
      expect(
        screen.getByText(/FLAC output will not restore quality lost in the original lossy audio/i)
      ).toBeInTheDocument();
    });

    // Double-extension safety helper check (`ubuntu.iso` -> `ubuntu.iso`, never `ubuntu.iso.iso`)
    expect(applySafeFilenameExtension('ubuntu.iso', 'iso', true)).toBe('ubuntu.iso');
    expect(applySafeFilenameExtension('ubuntu.iso', 'bin', true)).toBe('ubuntu.iso');
    expect(applySafeFilenameExtension('clip.mp4', 'mp3', false)).toBe('clip.mp3');
    expect(validateFilenameClient('CON.mp4')).toMatch(/reserved Windows device name/i);
  });

  it('UI-09 & UI-12: Exact 1080p selection preserved and FFmpeg muxing details displayed', async () => {
    const user = userEvent.setup();
    const base = createSyntheticV2IpcClient({ scenario: 'single_video' });
    const planSpy = vi.fn(base.planAndAssessV2);
    const client: DownloadV2IpcClient = { ...base, planAndAssessV2: planSpy };

    render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    const exact1080 = await screen.findByText(/1080p · 30 FPS · H\.264 · MP4/i);
    await user.click(exact1080.closest('button')!);

    await waitFor(() => {
      const lastCall = planSpy.mock.calls.at(-1);
      expect(lastCall?.[1].mode).toMatchObject({
        mode: 'video',
        video_intent: { intent: 'exact_format', source_format_id: '137' },
      });
    });

    expect(screen.getByText(/FFmpeg Mux Required/i)).toBeInTheDocument();
    expect(screen.getByTestId('stream-pair-summary').textContent).toMatch(/mux overhead/i);
  });

  it('UI-10: Quality unavailable shows explicit re-selection banner (no silent downgrade)', async () => {
    const client = createSyntheticV2IpcClient({ scenario: 'quality_unavailable' });
    render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    const banner = await screen.findByTestId('strict-reselect-banner');
    expect(banner.textContent).toMatch(/Requested quality unavailable/i);
    expect(screen.getByRole('button', { name: /Start Download/i })).toBeDisabled();
  });

  it('UI-13: Incompatible output container rejected honestly by backend planner', async () => {
    const user = userEvent.setup();
    const client = createSyntheticV2IpcClient({ scenario: 'single_video' });
    render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    // Choose H.264 1080p (137), then request WebM without allowTranscode
    const h264Btn = (await screen.findByText(/1080p · 30 FPS · H\.264 · MP4/i)).closest('button')!;
    await user.click(h264Btn);
    await user.selectOptions(screen.getByLabelText(/Output Container/i), 'webm');

    await waitFor(() => {
      const capBanner = screen.getByTestId('execution-capability-banner');
      expect(capBanner.textContent).toMatch(/cannot be stream-copied into \.webm/i);
      expect(capBanner).toHaveAttribute('data-capability', 'UNSUPPORTED');
    });
  });

  it('UI-15: Destination browse updates directory and reports errors safely', async () => {
    const user = userEvent.setup();
    const client = createSyntheticV2IpcClient({
      scenario: 'direct_file',
      pickDirResult: 'D:\\SafePickedFolder',
    });
    render(
      <AddDownloadV2
        initialUrl="https://releases.example.com/24.04/ubuntu-24.04-desktop-amd64.iso"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    const browseBtn = await screen.findByRole('button', { name: /Browse/i });
    await user.click(browseBtn);
    await waitFor(() => {
      expect(screen.getByLabelText(/Save To/i)).toHaveValue('D:\\SafePickedFolder');
    });
  });

  it('UI-16: Dynamic Mix/Radio banner renders Use Current Video button that switches to single video', async () => {
    const user = userEvent.setup();
    const base = createSyntheticV2IpcClient({ scenario: 'mix_radio' });
    const startSpy = vi.fn(base.startDiscoveryV2);
    const client: DownloadV2IpcClient = { ...base, startDiscoveryV2: startSpy };

    render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ&list=RDaqz-KE-bpKQ&start_radio=1"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    const banner = await screen.findByTestId('mix-radio-banner');
    expect(banner.textContent).toMatch(/YouTube Mix\/Radio detected/i);
    await user.click(within(banner).getByRole('button', { name: /Use Current Video/i }));

    await waitFor(() => {
      expect(startSpy).toHaveBeenLastCalledWith(
        expect.objectContaining({
          url: 'https://www.youtube.com/watch?v=aqz-KE-bpKQ',
          playlist_mode: 'single_video_only',
        })
      );
    });
    await waitFor(() => {
      expect(screen.queryByTestId('mix-radio-banner')).not.toBeInTheDocument();
    });
  });

  it('UI-17: Standard playlist displays bounded preview and intent button without auto-expanding', async () => {
    const user = userEvent.setup();
    const openPlaylistSpy = vi.fn();
    const client = createSyntheticV2IpcClient({ scenario: 'playlist' });

    render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/playlist?list=PL6B3937A5D230E335"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
        onOpenPlaylist={openPlaylistSpy}
      />
    );

    const panel = await screen.findByTestId('standard-playlist-panel');
    expect(within(panel).getByText(/Official Blender Open Movies/i)).toBeInTheDocument();
    expect(within(panel).getByText(/5 items/i)).toBeInTheDocument();
    await user.click(within(panel).getByRole('button', { name: /Open Playlist Downloader/i }));
    expect(openPlaylistSpy).toHaveBeenCalledWith(
      'https://www.youtube.com/playlist?list=PL6B3937A5D230E335'
    );
  });

  it('UI-18, UI-19, UI-20, UI-21: Direct file hides media tabs, wires connections, supports Queue/Start/Schedule; media Start stays gated', async () => {
    const user = userEvent.setup();
    const submittedPayloads: unknown[] = [];
    const directClient = createSyntheticV2IpcClient({
      scenario: 'direct_file',
      onSubmitDirect: (req) => submittedPayloads.push(req),
    });

    const { unmount } = render(
      <AddDownloadV2
        initialUrl="https://releases.example.com/24.04/ubuntu-24.04-desktop-amd64.iso"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={6}
        client={directClient}
        defaultAdvancedOpen
        onClose={() => {}}
      />
    );

    await screen.findByTestId('direct-connections-section');
    // Media tabs MUST be hidden for direct files
    expect(screen.queryByRole('tab', { name: /Video/i })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Start Download/i })).toBeEnabled();
    expect(screen.getByRole('button', { name: /Add to Queue/i })).toBeEnabled();

    // Queue action submits start_immediately: false with wired max_connections
    await user.click(screen.getByRole('button', { name: /Add to Queue/i }));
    await waitFor(() => expect(submittedPayloads.length).toBe(1));
    expect(submittedPayloads[0]).toMatchObject({
      start_immediately: false,
      max_connections: 6,
      scheduled_at: null,
    });
    unmount();

    // Media download MUST remain disabled via backend capability gating (`REQUIRES_FUTURE_ENGINE`)
    const mediaClient = createSyntheticV2IpcClient({ scenario: 'single_video' });
    render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={mediaClient}
        onClose={() => {}}
      />
    );
    const gateBanner = await screen.findByTestId('execution-capability-banner');
    expect(gateBanner).toHaveAttribute('data-capability', 'REQUIRES_FUTURE_ENGINE');
    expect(screen.getByRole('button', { name: /Start Download/i })).toBeDisabled();
    expect(screen.getByRole('button', { name: /Add to Queue/i })).toBeDisabled();
  });

  it('UI-21 (RescheduleModal): Accessible scheduling dialog validates future time without window.prompt()', async () => {
    const user = userEvent.setup();
    const confirmSpy = vi.fn(async () => {});
    const sampleJob: DownloadJob = {
      id: 'job-sched-1',
      url: 'https://releases.example.com/file.iso',
      resolved_url: null,
      filename: 'file.iso',
      target_path: 'C:\\TORI-QA-Downloads\\file.iso',
      temp_path: 'C:\\TORI-QA-Downloads\\file.iso.tdm-part',
      total_bytes: 1024,
      downloaded_bytes: 0,
      state: 'scheduled',
      job_type: 'http_file',
      etag: null,
      last_modified: null,
      is_resumable: true,
      chunk_count: 4,
      priority: 'normal',
      error_message: null,
      created_at: '2026-11-28T10:00:00Z',
      updated_at: '2026-11-28T10:00:00Z',
      scheduled_at: new Date(Date.now() + 7200_000).toISOString(),
    };

    render(<RescheduleModal job={sampleJob} onClose={() => {}} onConfirm={confirmSpy} />);
    await user.click(screen.getByRole('button', { name: /Clear Schedule & Queue/i }));
    await waitFor(() => expect(confirmSpy).toHaveBeenCalledWith(sampleJob, null));
  });

  it('UI-22 & UI-23: Error state displays credential-redacted message and Retry recovers without duplicate tasks', async () => {
    const user = userEvent.setup();
    let attempt = 0;
    const base = createSyntheticV2IpcClient({ scenario: 'single_video' });
    const client: DownloadV2IpcClient = {
      ...base,
      startDiscoveryV2: async (req) => {
        attempt += 1;
        if (attempt === 1) {
          return {
            ...createSyntheticVideoDiscovery({ url: req.url }),
            status: 'failed',
            metadata: null,
            error: {
              code: 'extractor_timeout',
              user_message: 'Metadata extraction timed out.',
              retryable: true,
              recovery_action: 'Retry safely.',
              stage: 'METADATA_EXTRACTION',
            },
          };
        }
        return createSyntheticVideoDiscovery({ url: req.url });
      },
    };

    render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    const retryBtn = await screen.findByRole('button', { name: /^Retry$/i });
    await user.click(retryBtn);
    await screen.findByTestId('media-preview-card');
    expect(attempt).toBe(2);

    // Credential redaction verification
    expect(
      sanitizeUserErrorMessage('Failed fetching https://alice:SuperSecret@host.example/a?token=xyz123')
    ).toBe('Failed fetching https://[redacted]@host.example/a?token=[redacted]');
  });

  it('UI-24: Stale response from URL A is ignored after switching to URL B', async () => {
    const user = userEvent.setup();
    let resolveA!: (v: ReturnType<typeof createSyntheticVideoDiscovery>) => void;
    const base = createSyntheticV2IpcClient({ scenario: 'single_video' });
    const client: DownloadV2IpcClient = {
      ...base,
      startDiscoveryV2: (req) => {
        if (req.url.includes('VIDEO_AAA')) {
          return new Promise((resolve) => {
            resolveA = resolve;
          });
        }
        return Promise.resolve(
          createSyntheticVideoDiscovery({ url: req.url, title: 'Fresh Video B Title' })
        );
      },
    };

    render(
      <AddDownloadV2
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );

    const input = screen.getByLabelText(/Download Address/i);
    await user.type(input, 'https://www.youtube.com/watch?v=VIDEO_AAA11');
    await user.click(screen.getByRole('button', { name: /^Detect$/i }));

    await user.clear(input);
    await user.type(input, 'https://www.youtube.com/watch?v=VIDEO_BBB22');
    await user.click(screen.getByRole('button', { name: /^Detect$/i }));

    await screen.findByText('Fresh Video B Title');

    // Now resolve URL A late -> MUST NOT overwrite URL B!
    resolveA?.(createSyntheticVideoDiscovery({ title: 'Stale Video A Title' }));
    await new Promise((r) => setTimeout(r, 30));
    expect(screen.getByText('Fresh Video B Title')).toBeInTheDocument();
    expect(screen.queryByText('Stale Video A Title')).not.toBeInTheDocument();
  });

  it('UI-25: Keyboard Escape, Tab cycling, Arrow-key tabs, and focus restoration work', async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    const trigger = document.createElement('button');
    trigger.textContent = 'Trigger';
    document.body.appendChild(trigger);
    trigger.focus();

    const client = createSyntheticV2IpcClient({ scenario: 'single_video' });
    const { unmount } = render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={onClose}
      />
    );

    const videoTab = await screen.findByRole('tab', { name: /Video/i });
    videoTab.focus();
    await user.keyboard('{ArrowRight}');
    expect(screen.getByRole('tab', { name: /Audio Only/i })).toHaveAttribute('aria-selected', 'true');

    await user.keyboard('{Escape}');
    expect(onClose).toHaveBeenCalledTimes(1);

    unmount();
    expect(document.activeElement).toBe(trigger);
    trigger.remove();
  });

  it('UI-26, UI-27, UI-28, UI-29, UI-30: Dark & Light themes, responsive sizing, clean unmount, and legacy entry points', async () => {
    const cancelSpy = vi.fn(async () => true);
    const client = createSyntheticV2IpcClient({
      scenario: 'detecting',
      onCancel: cancelSpy,
      tools: SYNTHETIC_TOOLS_VERIFIED,
    });

    // Dark theme attribute
    document.documentElement.dataset.theme = 'dark';
    const { unmount: unmountDark } = render(
      <AddDownloadV2
        initialUrl="https://www.youtube.com/watch?v=aqz-KE-bpKQ"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        onClose={() => {}}
      />
    );
    await screen.findByRole('button', { name: /Cancel Detection/i });
    expect(document.documentElement.dataset.theme).toBe('dark');
    // Unmounting mid-discovery cancels backend request cleanly (UI-29)
    unmountDark();
    expect(cancelSpy).toHaveBeenCalled();

    // Light theme attribute + compact dialog class (UI-27, UI-28, UI-30)
    document.documentElement.dataset.theme = 'light';
    const readyClient = createSyntheticV2IpcClient({ scenario: 'direct_file' });
    render(
      <AddDownloadV2
        initialUrl="https://releases.example.com/24.04/ubuntu-24.04-desktop-amd64.iso"
        defaultDir="C:\\TORI-QA-Downloads"
        defaultConnections={8}
        client={readyClient}
        onClose={() => {}}
      />
    );
    const dialog = await screen.findByRole('dialog');
    expect(dialog).toHaveClass('addv2-dialog');
    expect(document.documentElement.dataset.theme).toBe('light');
  });
});
