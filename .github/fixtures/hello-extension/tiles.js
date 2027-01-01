const React = require('react');
const { Grid } = require('@vicinae/api');

module.exports.default = () =>
  React.createElement(
    Grid,
    { columns: 4 },
    React.createElement(Grid.Item, { title: 'a blue tile', content: { color: '#0000ff' } }),
  );
