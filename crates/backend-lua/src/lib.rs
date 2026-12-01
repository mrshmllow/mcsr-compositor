use mlua::{Function, Lua, chunk};

wit_bindgen::generate!({
    world: "backend",
    path: "../../wit",
});

struct Component;

impl Guest for Component {
    fn init() -> ::core::result::Result<Initial, _rt::String> {
        Ok(Initial {
            background: spyglass::config::types::Rgba {
                r: 50,
                g: 168,
                b: 82,
                a: 255,
            },
        })
    }

    fn keycode() -> ::core::result::Result<Option<u32>, _rt::String> {
        todo!()
    }

    fn tick() -> ::core::result::Result<spyglass::config::types::Scene, _rt::String> {
        let lua = Lua::new();
        let globals = lua.globals();

        lua.load(chunk! {
        function greet(name)
            return "Hello from Lua, " .. name .. "!"
        end
        })
        .exec()
        .unwrap();

        let greet: Function = globals.get("greet").unwrap();
        let message: String = greet.call("ili").unwrap();

        Err(message)
    }
}

export!(Component);
