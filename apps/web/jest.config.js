module.exports = {
  testEnvironment: 'node',
  transform: {
    '^.+\\.tsx?$': [
      'ts-jest',
      // tsconfig.json keeps JSX for Next to compile; tests need it compiled here.
      { tsconfig: { jsx: 'react-jsx', module: 'commonjs', moduleResolution: 'node', esModuleInterop: true } },
    ],
  },
  moduleNameMapper: {
    '^@/(.*)$': '<rootDir>/src/$1',
  },
  setupFilesAfterEnv: ['<rootDir>/jest.setup.ts'],
  // Component tests opt into a DOM with an `@jest-environment jsdom` docblock.
  testMatch: ['**/__tests__/**/*.test.ts', '**/components/**/*.test.tsx'],
};
