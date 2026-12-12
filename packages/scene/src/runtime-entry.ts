// Entry for the prebuilt scene runtime (dist/scene-runtime.js). One React instance is shared by this
// runtime and every scene bundle, which map their imports of these specifiers to __ovs_modules.
import * as React from 'react'
import * as jsxRuntime from 'react/jsx-runtime'
import * as ReactDOM from 'react-dom'
import * as ReactDOMClient from 'react-dom/client'
import * as ovsScene from './index'

;(globalThis as unknown as { __ovs_modules: Record<string, unknown> }).__ovs_modules = {
  react: React,
  'react/jsx-runtime': jsxRuntime,
  'react-dom': ReactDOM,
  'react-dom/client': ReactDOMClient,
  '@ovs/scene': ovsScene,
}
