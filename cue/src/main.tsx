/// <reference types="vite/client" />
import React from 'react'
import ReactDOM from 'react-dom/client'
import '@fontsource/manrope/latin-400.css'
import '@fontsource/manrope/latin-500.css'
import '@fontsource/manrope/latin-600.css'
import '@fontsource/manrope/latin-700.css'
import '@fontsource/manrope/latin-800.css'
import App from './App'
import { LiveApp } from './LiveApp'
import { liveKey } from './live'
import './styles.css'
import './refinements.css'
import './simple.css'

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>{import.meta.env.MODE === 'producer' ? <LiveApp linkKey={liveKey()} /> : <App />}</React.StrictMode>,
)
