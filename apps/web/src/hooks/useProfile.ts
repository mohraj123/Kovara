import { useEffect, useState } from 'react';
import { ProfileContractClient, type ProfileData } from '@/lib/contract/profile';

type ProfileStatus = 'idle' | 'loading' | 'success' | 'not-found' | 'error';

export function useProfile(address?: string) {
  const [profile, setProfile] = useState<ProfileData | null>(null);
  const [status, setStatus] = useState<ProfileStatus>(address ? 'loading' : 'idle');
  const [error, setError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    if (!address) {
      setProfile(null);
      setError(null);
      setStatus('idle');
      return;
    }

    let cancelled = false;
    setProfile(null);
    setError(null);
    setStatus('loading');

    async function load() {
      try {
        const result = await ProfileContractClient.getProfile(address);
        if (cancelled) return;
        setProfile(result);
        setStatus(result ? 'success' : 'not-found');
      } catch (err) {
        if (cancelled) return;
        console.error('Failed to load profile:', err);
        setError(err instanceof Error ? err.message : 'Could not load this profile.');
        setStatus('error');
      }
    }

    load();
    return () => {
      cancelled = true;
    };
  }, [address, attempt]);

  return {
    profile,
    status,
    error,
    retry: () => setAttempt((current) => current + 1),
  };
}