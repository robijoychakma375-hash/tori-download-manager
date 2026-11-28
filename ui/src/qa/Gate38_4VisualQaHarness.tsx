import React, { useEffect, useMemo } from 'react';
import { AddDownloadV2 } from '../components/AddDownloadV2';
import { createSyntheticV2IpcClient } from '../test/syntheticV2Fixtures';

export interface Gate38_4VisualQaHarnessProps {
  scene: string;
  theme: 'dark' | 'light';
}

/**
 * Strictly DEV-only privacy-safe visual QA harness mounting the REAL `AddDownloadV2`
 * component with synthetic non-personal fixtures for Phase 23 screenshot verification.
 */
export const Gate38_4VisualQaHarness: React.FC<Gate38_4VisualQaHarnessProps> = ({
  scene,
  theme,
}) => {
  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    document.documentElement.dataset.accent = 'indigo';
    document.documentElement.style.backgroundColor = theme === 'dark' ? '#232326' : '#f5f5f8';
  }, [theme]);

  const { initialUrl, client, defaultAdvancedOpen, initialTab, initialAudioProfile } = useMemo(() => {
    switch (scene) {
      case 'empty':
        return {
          initialUrl: '',
          client: createSyntheticV2IpcClient({ scenario: 'empty' }),
          defaultAdvancedOpen: false,
          initialTab: undefined,
          initialAudioProfile: undefined,
        };
      case 'detecting':
        return {
          initialUrl: 'https://www.youtube.com/watch?v=aqz-KE-bpKQ',
          client: createSyntheticV2IpcClient({ scenario: 'detecting' }),
          defaultAdvancedOpen: false,
          initialTab: undefined,
          initialAudioProfile: undefined,
        };
      case 'audio_only_flac':
        return {
          initialUrl: 'https://www.youtube.com/watch?v=aqz-KE-bpKQ',
          client: createSyntheticV2IpcClient({ scenario: 'single_video' }),
          defaultAdvancedOpen: false,
          initialTab: 'audio' as const,
          initialAudioProfile: 'flac' as const,
        };
      case 'mix_radio':
        return {
          initialUrl: 'https://www.youtube.com/watch?v=aqz-KE-bpKQ&list=RDaqz-KE-bpKQ&start_radio=1',
          client: createSyntheticV2IpcClient({ scenario: 'mix_radio' }),
          defaultAdvancedOpen: false,
          initialTab: undefined,
          initialAudioProfile: undefined,
        };
      case 'playlist':
        return {
          initialUrl: 'https://www.youtube.com/playlist?list=PL6B3937A5D230E335',
          client: createSyntheticV2IpcClient({ scenario: 'playlist' }),
          defaultAdvancedOpen: false,
          initialTab: undefined,
          initialAudioProfile: undefined,
        };
      case 'direct_file':
        return {
          initialUrl: 'https://releases.example.com/24.04/ubuntu-24.04-desktop-amd64.iso',
          client: createSyntheticV2IpcClient({ scenario: 'direct_file' }),
          defaultAdvancedOpen: false,
          initialTab: undefined,
          initialAudioProfile: undefined,
        };
      case 'queue_scheduling':
        return {
          initialUrl: 'https://releases.example.com/24.04/ubuntu-24.04-desktop-amd64.iso',
          client: createSyntheticV2IpcClient({ scenario: 'direct_file' }),
          defaultAdvancedOpen: true,
          initialTab: undefined,
          initialAudioProfile: undefined,
        };
      case 'invalid_url':
        return {
          initialUrl: 'javascript:alert(1)',
          client: createSyntheticV2IpcClient({ scenario: 'invalid_url' }),
          defaultAdvancedOpen: false,
          initialTab: undefined,
          initialAudioProfile: undefined,
        };
      case 'discovery_error':
        return {
          initialUrl: 'https://www.youtube.com/watch?v=aqz-KE-bpKQ',
          client: createSyntheticV2IpcClient({ scenario: 'discovery_error' }),
          defaultAdvancedOpen: false,
          initialTab: undefined,
          initialAudioProfile: undefined,
        };
      default:
        return {
          initialUrl: 'https://www.youtube.com/watch?v=aqz-KE-bpKQ',
          client: createSyntheticV2IpcClient({ scenario: 'single_video' }),
          defaultAdvancedOpen: false,
          initialTab: undefined,
          initialAudioProfile: undefined,
        };
    }
  }, [scene]);

  return (
    <main
      style={{
        width: '100vw',
        height: '100vh',
        background: 'var(--win)',
        display: 'grid',
        placeItems: 'center',
      }}
    >
      <AddDownloadV2
        initialUrl={initialUrl}
        defaultDir="C:\TORI-QA-Downloads"
        defaultConnections={8}
        client={client}
        initialTab={initialTab}
        initialAudioProfile={initialAudioProfile}
        defaultAdvancedOpen={defaultAdvancedOpen}
        onClose={() => {}}
      />
    </main>
  );
};
