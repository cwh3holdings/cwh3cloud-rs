<?php

namespace App;

use Illuminate\Support\ServiceProvider;
use Laravel\Reverb\ApplicationManager;

class ReverbServiceProvider extends ServiceProvider
{
    public function register(): void
    {
        $this->callAfterResolving(
            ApplicationManager::class,
            fn (ApplicationManager $manager) => $manager->extend(
                'sites',
                fn ($app) => new SiteApplicationProvider(
                    $app['config']['reverb.apps.path'],
                    $app['config']['reverb.apps.total_connections'],
                ),
            ),
        );
    }
}
