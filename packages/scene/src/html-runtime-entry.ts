// Entry for dist/scene-html-runtime.js, injected at the top of HTML scenes that do not drive window.__ovs themselves.
import { installHtmlRuntime } from './html-runtime'

installHtmlRuntime(window)
