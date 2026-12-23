<?php

namespace App;

use Illuminate\Support\Collection;
use Laravel\Reverb\Application;
use Laravel\Reverb\Contracts\ApplicationProvider;
use Laravel\Reverb\Exceptions\InvalidApplication;

/**
 * The Sites whose Realtime Service is on, from the file cwh3-site-realtime writes. It is read
 * again whenever it changes, so turning one Site on or off never disconnects the others.
 */
class SiteApplicationProvider implements ApplicationProvider
{
    /** @var Collection<int, Application> */
    private Collection $applications;

    private ?string $version = null;

    /**
     * @param  int  $totalConnections  How many connections all Sites may have open together
     */
    public function __construct(private readonly string $path, private readonly int $totalConnections)
    {
        $this->applications = new Collection;
    }

    /** @return Collection<int, Application> */
    public function all(): Collection
    {
        $this->refresh();

        return $this->applications;
    }

    public function findById(string $id): Application
    {
        return $this->all()->first(fn (Application $app) => $app->id() === $id) ?? throw new InvalidApplication;
    }

    public function findByKey(string $key): Application
    {
        return $this->all()->first(fn (Application $app) => $app->key() === $key) ?? throw new InvalidApplication;
    }

    private function refresh(): void
    {
        clearstatcache(true, $this->path);
        $stat = @stat($this->path);
        $version = $stat === false ? 'missing' : $stat['ino'].':'.$stat['mtime'].':'.$stat['size'];

        if ($version === $this->version) {
            return;
        }

        $sites = $stat === false ? [] : json_decode((string) @file_get_contents($this->path), true);

        // A file that can't be read keeps the Sites it had, so connected clients stay connected.
        if (! is_array($sites)) {
            return;
        }

        $this->version = $version;
        $share = intdiv($this->totalConnections, max(1, count($sites)));
        $this->applications = collect($sites)->values()->map(fn (array $site) => new Application(
            id: $site['id'],
            key: $site['key'],
            secret: $site['secret'],
            pingInterval: 60,
            activityTimeout: 30,
            allowedOrigins: ['*'],
            maxMessageSize: 10_000,
            maxConnections: $share,
        ));
    }
}
