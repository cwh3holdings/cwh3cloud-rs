export type SharedProps = {
    name: string;
    status: string | null;
    auth: { user: { name: string; email: string } | null };
    site_names: string[];
    sidebar_sites: { name: string; domain: string }[];
    /** Whether a server update is running, or about to start by itself after the Console updated. */
    server_updating: boolean;
};
