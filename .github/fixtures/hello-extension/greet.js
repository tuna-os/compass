module.exports.default = async (props) => {
  require('node:fs').writeFileSync(__dirname + '/greeted.txt', 'hi ' + props.arguments.name);
};
