export type SharedProps = {
    name: string;
    status: string | null;
    auth: { user: { name: string; email: string } | null };
    site_names: string[];
    sidebar_sites: { name: string; domain: string }[];
    /** From the last alert checks; null while signed out. `is_failing`: on, but they can't reach anyone. */
    alert_status: { is_on: boolean; is_failing: boolean; open: number } | null;
    /** Whether a server update is running, or about to start by itself after the Console updated. */
    server_updating: boolean;
};
