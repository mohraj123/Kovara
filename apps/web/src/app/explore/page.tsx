'use client';

import { useRef, useState } from 'react';
import SearchBar from '../../components/SearchBar';
import EmptyState from '../../components/EmptyState';
import { PostCardSkeletonList } from '../../components/Skeleton';
import { env } from '../../../config';

interface Post {
  id: string;
  author: string;
  content: string;
  tip_total: string;
  timestamp: string;
}

interface SearchResponse {
  posts: Post[];
  total: number;
  has_more: boolean;
}

function isPost(value: unknown): value is Post {
  if (typeof value !== 'object' || value === null) return false;
  const v = value as Record<string, unknown>;
  return (
    typeof v.id === 'string' &&
    typeof v.author === 'string' &&
    typeof v.content === 'string' &&
    typeof v.tip_total === 'string' &&
    typeof v.timestamp === 'string'
  );
}

function parseSearchResponse(value: unknown): SearchResponse {
  if (typeof value !== 'object' || value === null) {
    throw new Error('Search response was not in the expected format.');
  }
  const v = value as Record<string, unknown>;
  if (!Array.isArray(v.posts) || !v.posts.every(isPost) || typeof v.total !== 'number' || typeof v.has_more !== 'boolean') {
    throw new Error('Search response was not in the expected format.');
  }
  return { posts: v.posts, total: v.total, has_more: v.has_more };
}

function formatTimestamp(timestamp: string): string {
  const seconds = Number(timestamp);
  if (!Number.isFinite(seconds) || seconds <= 0) return 'Unknown date';
  const date = new Date(seconds * 1000);
  if (Number.isNaN(date.getTime())) return 'Unknown date';
  return date.toLocaleDateString();
}

export default function ExplorePage() {
  const [posts, setPosts] = useState<Post[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState('');
  const [hasSearched, setHasSearched] = useState(false);
  const requestIdRef = useRef(0);

  const handleSearch = async (nextQuery: string) => {
    const trimmed = nextQuery.trim();
    if (!trimmed) {
      setQuery('');
      setPosts([]);
      setError(null);
      setHasSearched(false);
      return;
    }

    const requestId = ++requestIdRef.current;
    setLoading(true);
    setError(null);
    setQuery(trimmed);
    setHasSearched(true);

    try {
      const response = await fetch(`${env.indexerApiUrl}/api/search/posts`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ query: trimmed, limit: 20, offset: 0 }),
      });

      if (!response.ok) {
        throw new Error(`Search failed: ${response.statusText}`);
      }

      const data = parseSearchResponse(await response.json());
      if (requestId !== requestIdRef.current) return;
      setPosts(data.posts);
    } catch (err) {
      if (requestId !== requestIdRef.current) return;
      setError(err instanceof Error ? err.message : 'Search failed');
      setPosts([]);
    } finally {
      if (requestId === requestIdRef.current) setLoading(false);
    }
  };

  const statusMessage = loading
    ? 'Searching posts.'
    : error
      ? `Search failed: ${error}`
      : !hasSearched
        ? 'Enter a search query to explore posts.'
        : posts.length === 0
          ? `No results found for "${query}".`
          : `${posts.length} posts found for "${query}".`;

  return (
    <main className="container mx-auto px-4 py-8" aria-labelledby="explore-heading">
      <h1 id="explore-heading" className="text-3xl font-bold mb-8">
        Explore Posts
      </h1>

      <div className="mb-8">
        <SearchBar onSearch={handleSearch} onClear={() => handleSearch('')} />
      </div>

      <div className="sr-only" aria-live="polite" aria-atomic="true" role="status">
        {statusMessage}
      </div>

      <div>
        {loading && (
          <div className="my-4" aria-hidden="true">
            <PostCardSkeletonList count={3} />
          </div>
        )}

        {error && (
          <div role="alert" className="bg-red-100 border border-red-400 text-red-700 px-4 py-3 rounded mb-4">
            {error}
          </div>
        )}
      </div>

      {posts.length > 0 && (
        <section aria-label="Search Results" className="space-y-4">
          {posts.map((post) => (
            <article
              key={post.id}
              tabIndex={0}
              className="bg-white border border-gray-200 rounded-lg p-6 shadow-sm focus:outline-none focus:ring-2 focus:ring-blue-500"
            >
              <div className="flex justify-between items-start mb-2 gap-4">
                <span className="text-sm text-gray-600 break-all">By {post.author || 'Unknown author'}</span>
                <time className="text-sm text-gray-500 shrink-0">{formatTimestamp(post.timestamp)}</time>
              </div>
              <p className="text-gray-900 mb-2 whitespace-pre-wrap break-words">{post.content || '[No content]'}</p>
              <p className="text-sm text-gray-600">Tips: {post.tip_total || '0'}</p>
            </article>
          ))}
        </section>
      )}

      {!loading && !error && !hasSearched && posts.length === 0 && (
        <EmptyState
          icon="🔍"
          title="Search posts"
          description="Enter a search query above to discover posts from across the network."
        />
      )}

      {!loading && !error && hasSearched && posts.length === 0 && (
        <EmptyState
          icon="🗂️"
          title="No results found"
          description={`No posts matched "${query}". Try different keywords.`}
        />
      )}
    </main>
  );
}
