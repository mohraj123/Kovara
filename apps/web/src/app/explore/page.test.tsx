import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import ExplorePage from './page';

jest.mock('../../../config', () => ({
  env: { indexerApiUrl: 'https://indexer.test' },
}));

describe('ExplorePage', () => {
  beforeEach(() => {
    global.fetch = jest.fn();
  });

  afterEach(() => {
    jest.clearAllMocks();
  });

  it('distinguishes empty query state from no results', async () => {
    (global.fetch as jest.Mock).mockResolvedValueOnce({
      ok: true,
      json: async () => ({ posts: [], total: 0, has_more: false }),
    });

    render(<ExplorePage />);
    expect(screen.getByText('Search posts')).toBeInTheDocument();

    fireEvent.change(screen.getByPlaceholderText('Search posts...'), { target: { value: 'nothing' } });
    fireEvent.click(screen.getByRole('button', { name: 'Search' }));

    expect(await screen.findByText('No results found')).toBeInTheDocument();
    expect(screen.getByText('No posts matched "nothing". Try different keywords.')).toBeInTheDocument();
  });

  it('announces search status accessibly', async () => {
    (global.fetch as jest.Mock).mockResolvedValueOnce({
      ok: true,
      json: async () => ({ posts: [{ id: '1', author: 'a', content: 'hello', tip_total: '1', timestamp: '1700000000' }], total: 1, has_more: false }),
    });

    render(<ExplorePage />);
    fireEvent.change(screen.getByPlaceholderText('Search posts...'), { target: { value: 'hello' } });
    fireEvent.click(screen.getByRole('button', { name: 'Search' }));

    await waitFor(() => {
      expect(screen.getByRole('status')).toHaveTextContent('1 posts found for "hello".');
    });
  });

  it('renders long content and invalid timestamps safely', async () => {
    (global.fetch as jest.Mock).mockResolvedValueOnce({
      ok: true,
      json: async () => ({ posts: [{ id: '1', author: 'verylongauthor', content: 'x'.repeat(500), tip_total: '2', timestamp: 'not-a-number' }], total: 1, has_more: false }),
    });

    render(<ExplorePage />);
    fireEvent.change(screen.getByPlaceholderText('Search posts...'), { target: { value: 'long' } });
    fireEvent.click(screen.getByRole('button', { name: 'Search' }));

    expect(await screen.findByText('x'.repeat(500))).toBeInTheDocument();
    expect(screen.getByText('Unknown date')).toBeInTheDocument();
  it('shows validation error state for malformed payloads', async () => {
    (global.fetch as jest.Mock).mockResolvedValueOnce({
      ok: true,
      json: async () => ({ posts: [{ bad: true }] }),
    });

    render(<ExplorePage />);
    fireEvent.change(screen.getByPlaceholderText('Search posts...'), { target: { value: 'stellar' } });
    fireEvent.click(screen.getByRole('button', { name: 'Search' }));

    expect(await screen.findByRole('alert')).toHaveTextContent('Search response was not in the expected format.');
  });

  it('ignores stale search responses', async () => {
    let resolveFirst: (value: unknown) => void = () => {};
    const first = new Promise((resolve) => { resolveFirst = resolve; });
    (global.fetch as jest.Mock)
      .mockImplementationOnce(() => first)
      .mockResolvedValueOnce({
        ok: true,
        json: async () => ({ posts: [{ id: '2', author: 'b', content: 'new', tip_total: '0', timestamp: '1' }], total: 1, has_more: false }),
      });

    render(<ExplorePage />);
    const input = screen.getByPlaceholderText('Search posts...');
    fireEvent.change(input, { target: { value: 'first' } });
    fireEvent.click(screen.getByRole('button', { name: 'Search' }));
    fireEvent.change(input, { target: { value: 'second' } });
    fireEvent.click(screen.getByRole('button', { name: 'Search' }));

    await screen.findByText('new');
    resolveFirst({
      ok: true,
      json: async () => ({ posts: [{ id: '1', author: 'a', content: 'old', tip_total: '0', timestamp: '1' }], total: 1, has_more: false }),
    });

    await waitFor(() => {
      expect(screen.queryByText('old')).not.toBeInTheDocument();
      expect(screen.getByText('new')).toBeInTheDocument();
    });
  });

  it('appends next page without duplicates', async () => {
    (global.fetch as jest.Mock)
      .mockResolvedValueOnce({
        ok: true,
        json: async () => ({ posts: [{ id: '1', author: 'a', content: 'one', tip_total: '0', timestamp: '1' }], total: 2, has_more: true }),
      })
      .mockResolvedValueOnce({
        ok: true,
        json: async () => ({ posts: [{ id: '1', author: 'a', content: 'one', tip_total: '0', timestamp: '1' }, { id: '2', author: 'b', content: 'two', tip_total: '0', timestamp: '2' }], total: 2, has_more: false }),
      });

    render(<ExplorePage />);
    fireEvent.change(screen.getByPlaceholderText('Search posts...'), { target: { value: 'stellar' } });
    fireEvent.click(screen.getByRole('button', { name: 'Search' }));
    await screen.findByText('one');

    fireEvent.click(screen.getByRole('button', { name: 'Load more' }));
    await screen.findByText('two');

    expect(screen.getAllByText('one')).toHaveLength(1);
    const secondCall = (global.fetch as jest.Mock).mock.calls[1];
    expect(JSON.parse(secondCall[1].body).offset).toBe(1);
    expect(JSON.parse(secondCall[1].body).query).toBe('stellar');
  });
});
