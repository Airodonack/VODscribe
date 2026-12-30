# The page

The app's interface, a SvelteKit single page built statically into the app.

- `app.html`: the HTML shell.
- `app.css`: the colours, light and dark, and the styles every view shares.
- `hooks.client.ts`: before anything else starts, has the app log what nothing on the page catches, and loads the choices the page remembers.
- [`lib`](lib): the components and modules.
- [`routes`](routes): the one page.
