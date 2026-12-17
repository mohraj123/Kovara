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
  });
});
