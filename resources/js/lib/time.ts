const UNITS: [number, string][] = [
    [60 * 60 * 24 * 365, 'year'],
    [60 * 60 * 24 * 30, 'month'],
    [60 * 60 * 24 * 7, 'week'],
    [60 * 60 * 24, 'day'],
    [60 * 60, 'hour'],
    [60, 'minute'],
    [1, 'second'],
];

function largestUnit(seconds: number): string {
    for (const [size, unit] of UNITS) {
        const count = Math.floor(seconds / size);
        if (count >= 1) {
            return `${count} ${unit}${count === 1 ? '' : 's'}`;
        }
    }
    return '0 seconds';
}

/** "5 minutes ago", like Carbon's diffForHumans(). */
export function timeAgo(iso: string): string {
    const seconds = Math.max(1, Math.floor((Date.now() - new Date(iso).getTime()) / 1000));
    return `${largestUnit(seconds)} ago`;
}

/** "in 5 hours", for a time still to come. */
export function timeFromNow(iso: string): string {
    const seconds = Math.max(1, Math.floor((new Date(iso).getTime() - Date.now()) / 1000));
    return `in ${largestUnit(seconds)}`;
}

/** "3 days", for how long the Shared Server has been up. */
export function duration(seconds: number): string {
    return largestUnit(seconds);
}

export function shortSha(commit: string | null): string | null {
    return commit ? commit.slice(0, 7) : null;
}
