import { createRouter } from '@tanstack/react-router'
import { routeTree } from './routeTree.gen'

export function getRouter() {
  return createRouter({
    routeTree,
    scrollRestoration: true,
    // app.css scrolls smoothly for in-page links. A new page starts at the top, and a page
    // you go back to is where you left it, without the scroll being animated.
    scrollRestorationBehavior: 'instant',
    defaultPreload: 'intent',
  })
}

declare module '@tanstack/react-router' {
  interface Register {
    router: ReturnType<typeof getRouter>
  }
}
