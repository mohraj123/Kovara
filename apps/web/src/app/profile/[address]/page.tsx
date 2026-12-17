'use client';

import Link from 'next/link';
import { useProfile } from '@/hooks/useProfile';
import { sanitizeBannerUrl } from '@/utils/sanitizeUrl';

interface ProfilePageProps {
  params: { address: string };
}

const actionClassName =
  'inline-flex items-center justify-center rounded-lg border border-[var(--border)] px-4 py-2 text-sm font-semibold transition-colors hover:border-violet-500/60 hover:text-violet-300';

export default function ProfilePage({ params }: ProfilePageProps) {
  const { profile, status, error, retry } = useProfile(params.address);

  return (
    <main className="container mx-auto max-w-2xl px-4 py-10">
      <h1 className="mb-6 text-2xl font-bold">Profile</h1>

      {status === 'loading' && (
        <section
          aria-busy="true"
          aria-live="polite"
          className="rounded-xl border border-[var(--border)] bg-[var(--muted)]/30 p-6"
        >
          <p role="status" className="animate-pulse text-[var(--text-muted)]">
            Loading profile…
          </p>
          <Link className={`${actionClassName} mt-5`} href="/explore">
            Back to Explore
          </Link>
        </section>
      )}

      {status === 'not-found' && (
        <section
          role="status"
          className="rounded-xl border border-[var(--border)] bg-[var(--muted)]/30 p-6"
        >
          <h2 className="text-lg font-semibold">Profile not found</h2>
          <p className="mt-2 text-sm text-[var(--text-muted)]">
            There is no profile for this address yet.
          </p>
          <div className="mt-5 flex flex-wrap gap-3">
            <button className={actionClassName} type="button" onClick={retry}>
              Try again
            </button>
            <Link className={actionClassName} href="/profile/edit">
              Create a profile
            </Link>
            <Link className={actionClassName} href="/explore">
              Explore
            </Link>
          </div>
        </section>
      )}

      {status === 'error' && (
        <section
          role="alert"
          className="rounded-xl border border-red-300 bg-red-50 p-6 text-red-800 dark:border-red-900 dark:bg-red-900/20 dark:text-red-300"
        >
          <h2 className="text-lg font-semibold">Could not load profile</h2>
          <p className="mt-2 text-sm">{error}</p>
          <div className="mt-5 flex flex-wrap gap-3">
            <button className={actionClassName} type="button" onClick={retry}>
              Retry
            </button>
            <Link className={actionClassName} href="/explore">
              Back to Explore
            </Link>
          </div>
        </section>
      )}

      {status === 'success' && profile && (
        <article className="rounded-xl border border-[var(--border)] bg-[var(--muted)]/30 p-6">
          <div className="flex items-center gap-4">
            {sanitizeBannerUrl(profile.avatarUrl) ? (
              <img
                src={sanitizeBannerUrl(profile.avatarUrl)}
                alt=""
                className="h-16 w-16 rounded-full object-cover"
              />
            ) : (
              <div
                aria-hidden="true"
                className="flex h-16 w-16 items-center justify-center rounded-full bg-violet-600/20 text-xl font-bold text-violet-300"
              >
                {(profile.username || '?').slice(0, 1).toUpperCase()}
              </div>
            )}
            <div className="min-w-0">
              <h2 className="text-xl font-semibold">
                {profile.username || 'Unnamed profile'}
              </h2>
              <p className="break-all font-mono text-xs text-[var(--text-muted)]">
                {params.address}
              </p>
            </div>
          </div>
          <p className="mt-6 whitespace-pre-wrap text-sm">
            {profile.bio || 'No bio added yet.'}
          </p>
          <Link className={`${actionClassName} mt-6`} href="/explore">
            Explore
          </Link>
        </article>
      )}
    </main>
  );
}
