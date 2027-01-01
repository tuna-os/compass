const React = require('react');
const { Detail } = require('@vicinae/api');

module.exports.default = () => React.createElement(Detail, { navigationTitle: 'Reading a greeting', markdown: 'A detail from the extension' });
